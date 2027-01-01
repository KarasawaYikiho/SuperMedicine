"""插件基类与最小执行契约。

插件执行契约（P0，保持最小稳定面）：
- 输入：``action: str``、``params: dict``、可选只读 ``context: dict``。
- 权限：插件不得自行作为权限入口；生产执行必须经由 Kernel/PermissionEngine。
- 输出：所有结果统一为 ``status/plugin/action/output/error/metadata`` 形状。
- 错误：插件加载、未知动作、非法输入、运行期异常均隔离为结构化 ``plugin_error``。
- 边界：医疗/统计插件应在 ``metadata`` 或顶层结果携带当前阶段医疗/统计边界说明。
"""

from __future__ import annotations
from copy import deepcopy
from dataclasses import dataclass, field
from functools import lru_cache
import inspect
import hashlib
import importlib
import importlib.machinery
import importlib.util
import sys
from pathlib import Path, PureWindowsPath
from typing import Any

import yaml

from permission.redaction import redact_sensitive


PLUGIN_CONTRACT_VERSION = "2026-05-p0"


@lru_cache(maxsize=128)
def _parse_manifest(text: str) -> Any:
    # Cache by actual content, not mtime. A same-size replacement or a
    # removed file must be visible during the very next discovery.
    return yaml.safe_load(text)


def plugin_result(
    *,
    status: str,
    plugin: str,
    action: str,
    output: Any = None,
    error: str | None = None,
    metadata: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Return the stable minimal plugin execution result shape."""
    return {
        "status": status,
        "plugin": plugin,
        "action": action,
        "output": redact_sensitive(output),
        "error": redact_sensitive(error),
        "metadata": redact_sensitive(
            {"contract_version": PLUGIN_CONTRACT_VERSION, **(metadata or {})}
        ),
    }


@dataclass
class PluginMeta:
    name: str
    version: str
    type: str
    language: str = "python"
    entry: str = "main.py"
    permissions_required: list[str] = field(default_factory=list)
    provides: list[dict[str, Any]] = field(default_factory=list)
    required: bool = False
    disable_supported: bool = True

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> PluginMeta:
        for flag in ("required", "disable_supported"):
            if flag in data and not isinstance(data[flag], bool):
                raise ValueError(f"Plugin {flag} must be a boolean")
        entry = data.get("entry", data.get("entrypoint", "main.py"))
        if (not isinstance(entry, str) or not entry.strip() or PureWindowsPath(entry).anchor
                or ".." in PureWindowsPath(entry).parts or ":" in entry):
            raise ValueError("Plugin entry must be a relative file inside the plugin directory")
        for key in ("name", "id"):
            if key in data and (not isinstance(data[key], str) or not data[key].strip()):
                raise ValueError(f"Plugin {key} must be a non-empty string")
        if "provides" in data and not isinstance(data["provides"], list):
            raise ValueError("Plugin provides must be a list")
        tool_id = str(data.get("id") or data["name"])
        raw_provides = data.get("provides") or [
            {
                "id": f"workspace.tool.{tool_id}",
                "description": str(
                    data.get("description") or data.get("name") or tool_id
                ),
            }
        ]
        return cls(
            name=tool_id if "entrypoint" in data else data["name"],
            version=data["version"],
            type=data.get("type", "tool"),
            language=data.get("language", "python"),
            entry=entry,
            permissions_required=data.get("permissions_required", []),
            provides=raw_provides,
            required=data.get("required", False),
            disable_supported=data.get("disable_supported", True),
        )

    @classmethod
    def from_manifest(cls, path: Path) -> PluginMeta:
        """Parse either plugin.yaml or tool.yaml through one canonical path."""
        text = path.read_text(encoding="utf-8")
        data = deepcopy(_parse_manifest(text)) if len(text) <= 65536 else yaml.safe_load(text)
        if not isinstance(data, dict) or not (data.get("name") or data.get("id")):
            raise ValueError(f"Invalid plugin manifest: {path}")
        return cls.from_dict(data)


class BasePlugin:
    def __init__(self, meta: PluginMeta, plugin_dir: Path):
        self._meta = meta
        self._plugin_dir = plugin_dir

    @property
    def meta(self) -> PluginMeta:
        return self._meta

    @property
    def name(self) -> str:
        return self._meta.name

    @property
    def plugin_dir(self) -> Path:
        """Filesystem location of the manifest, for runtime validation only."""
        return self._plugin_dir

    def execute(
        self,
        action: str,
        params: dict[str, Any] | None = None,
        context: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        """执行插件动作。

        默认实现按 plugin.yaml 的 entry 动态加载 Python 插件入口，并调用入口模块的
        execute(action, params, context=None) 函数。这样现有注册中心仍可返回 BasePlugin，
        同时 CLI/Kernel 可以走真实插件执行路径。调用方应使用 Kernel 完成权限检查；
        本方法只负责隔离插件异常并规范化输出形状。
        """
        params = params or {}
        context = context or {}
        denied = self._direct_execution_denied(action, context)
        if denied is not None:
            return denied
        if self._meta.language != "python":
            return plugin_result(
                status="plugin_error",
                action=action,
                plugin=self.name,
                error=f"Unsupported plugin language: {self._meta.language}",
            )

        entry_path = self._plugin_dir / self._meta.entry
        if not entry_path.is_file() or not entry_path.resolve().is_relative_to(self._plugin_dir.resolve()):
            return plugin_result(
                status="plugin_error",
                action=action,
                plugin=self.name,
                error=f"Plugin entry not found: {entry_path}",
            )

        try:
            module = self._load_entry_module(entry_path)
        except Exception as exc:
            return plugin_result(
                status="plugin_error",
                action=action,
                plugin=self.name,
                error=f"Plugin entry load failed: {exc}",
            )
        if not hasattr(module, "execute"):
            return plugin_result(
                status="plugin_error",
                action=action,
                plugin=self.name,
                error=f"Plugin '{self.name}' entry has no execute(action, params, context=None) function.",
            )
        try:
            execute_fn = module.execute
            if len(inspect.signature(execute_fn).parameters) >= 3:
                result = execute_fn(action, params, context)
            else:
                result = execute_fn(action, params)
        except Exception as exc:
            return plugin_result(
                status="plugin_error",
                action=action,
                plugin=self.name,
                error=f"Plugin execution failed: {exc}",
            )
        if not isinstance(result, dict):
            return plugin_result(
                status="plugin_error",
                action=action,
                plugin=self.name,
                error=f"Plugin '{self.name}' returned non-dict result.",
            )
        return self._normalize_result(action, result)

    def health_check(self) -> bool:
        return True

    def _direct_execution_denied(
        self, action: str, context: dict[str, Any]
    ) -> dict[str, Any] | None:
        security = context.get("security") if isinstance(context, dict) else None
        if (
            isinstance(security, dict)
            and security.get("permission_checked") is True
            and security.get("permission_entrypoint") == "kernel"
        ):
            return None
        return plugin_result(
            status="denied",
            action=action,
            plugin=self.name,
            error="Plugin direct execution denied: production execution must provide Kernel permission proof.",
            metadata={
                "security": {
                    "permission": "denied",
                    "permission_checked": False,
                    "permission_entrypoint": "direct",
                    "required_permission_proof": "context.security.permission_checked=true and permission_entrypoint=kernel",
                }
            },
        )

    def _load_entry_module(self, entry_path: Path):
        """加载插件入口；优先按包导入以支持入口中的相对 import。"""
        resolved = entry_path.resolve()
        package_root = Path(__file__).resolve().parent
        if resolved.is_relative_to(package_root):
            parts = resolved.relative_to(package_root).with_suffix("").parts
            return importlib.import_module(".".join(("plugins", *parts)))

        # A custom installation can have the same manifest name and path
        # suffix as a built-in. Keep sibling imports local to that directory.
        if resolved.suffix != ".py" or "." in resolved.stem:
            raise ImportError("Invalid Python plugin entry filename")
        identifier = hashlib.sha256(str(resolved.parent).encode()).hexdigest()
        namespace = f"_supermedicine_plugin_{identifier}"
        if namespace not in sys.modules:
            package = importlib.machinery.ModuleSpec(namespace, loader=None, is_package=True)
            package.submodule_search_locations = [str(resolved.parent)]
            sys.modules.setdefault(namespace, importlib.util.module_from_spec(package))
        return importlib.import_module(f"{namespace}.{resolved.stem}")

    def _normalize_result(self, action: str, result: dict[str, Any]) -> dict[str, Any]:
        """Normalize legacy plugin result dictionaries to the stable contract shape."""
        status = result.get("status") or "success"
        output = result.get("output", result.get("result"))
        raw_metadata = result.get("metadata")
        metadata: dict[str, Any] = (
            raw_metadata if isinstance(raw_metadata, dict) else {}
        )
        for key in (
            "medical_boundary",
            "statistics_boundary",
            "audit",
            "resource",
            "security",
        ):
            if key in result and key not in metadata:
                metadata[key] = result[key]
        metadata.setdefault("resource", {"kind": "plugin", "plugin": self.name})
        metadata.setdefault(
            "security",
            {"permission_entrypoint": "kernel", "plugin_direct_execution": True},
        )
        return plugin_result(
            status=status,
            plugin=str(result.get("plugin") or self.name),
            action=str(result.get("action") or action),
            output=output,
            error=result.get("error"),
            metadata=metadata,
        )
