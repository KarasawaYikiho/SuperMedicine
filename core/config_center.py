"""配置中心 — YAML 配置管理，支持 SM_* 环境变量覆盖"""

from __future__ import annotations

import math
import os
import logging
import shlex
from copy import deepcopy
from pathlib import Path
from typing import Any

import yaml

from permission.redaction import redact_sensitive
from core.llm_providers.config import LLMProviderConfig, safe_base_url, sanitized_headers, validate_base_url
from core.secure_files import atomic_write, exclusive_writer, read_snapshot, secure_config_permissions
from permission.access_mode import AccessMode, AccessModePolicy, normalize_access_mode


logger = logging.getLogger(__name__)

CONFIG_PATH_ENV = "SM_CONFIG"


class ConfigConflictError(ValueError):
    """A concurrent editor made an incompatible change to the same section."""


def _same_setting(left: Any, right: Any) -> bool:
    """YAML distinguishes boolean flags from the numeric values 0 and 1."""
    if left is right:
        return True
    if type(left) is not type(right):
        return False
    if isinstance(left, dict):
        return left.keys() == right.keys() and all(_same_setting(left[k], right[k]) for k in left)
    if isinstance(left, list):
        return len(left) == len(right) and all(_same_setting(a, b) for a, b in zip(left, right))
    return bool(left == right)


def _merge_sections(
    original: dict[str, Any], edited: dict[str, Any], current: dict[str, Any]
) -> dict[str, Any]:
    """Preserve independent edits, but never split an atomic section such as llm."""
    missing = object()
    merged = dict(current)
    for key in original.keys() | edited.keys():
        before = original.get(key, missing)
        after = edited.get(key, missing)
        latest = current.get(key, missing)
        if _same_setting(after, before) or _same_setting(after, latest):
            continue
        if not _same_setting(latest, before):
            raise ConfigConflictError("Configuration changed concurrently; reload and retry")
        if after is missing:
            merged.pop(key, None)
        else:
            merged[key] = after
    return merged


def resolve_config_path(
    project_root: str | Path | None = None,
    *,
    environ: dict[str, str] | None = None,
) -> Path:
    """Resolve the runtime config path without changing explicitly injected paths."""

    env = os.environ if environ is None else environ
    override = env.get(CONFIG_PATH_ENV, "").strip()
    if override:
        return Path(override).expanduser()
    root = Path.cwd() if project_root is None else Path(project_root)
    return root / ".supermedicine" / "config.yaml"


DEFAULT_EXPERIMENT_GUIDE_CONFIG: dict[str, Any] = {
    "enabled": True,
    "allowed_plugins": ["experiment-wb"],
    "allowed_actions": [
        "experiment.wb.normalize_loading",
        "experiment.wb.antibody_dilution",
    ],
    "allowed_protocol_sources": ["builtin"],
    "log_dir": ".supermedicine/logs",
    "max_log_bytes": 1024 * 1024,
    "max_steps": 50,
    "max_prompt_length": 8000,
    "allow_network": False,
    "allow_external_api": False,
    "on_error": "record_and_stop",
}


DEFAULT_LOG_REPORT_CONFIG: dict[str, Any] = {
    "log_dir": ".supermedicine/logs",
    "max_message_length": 10000,
    "max_records_per_session": 1000,
    "max_file_bytes": 1024 * 1024,
    "redact": True,
}

DEFAULT_APPLICATION_LOG_CONFIG: dict[str, Any] = {
    "max_total_bytes": 1024 * 1024 * 1024,
}


DEFAULT_FILE_ACCESS_CONFIG: dict[str, Any] = {
    "mode": AccessMode.CONSERVATIVE.value,
    "authorized_external_roots": [],
    "full_mode_confirmed": False,
}


DEFAULT_RAG_CONFIG: dict[str, Any] = {
    "provider": "local",
    "local_backend": "lexical",
    "top_k": 6,
    "min_score": 0.05,
    "external_provider": "pubmed",
    "external_fallback": "local_only",
    "timeout_seconds": 10.0,
    "chunk_size": 1200,
    "chunk_overlap": 150,
    "max_context_chars": 12000,
}


DEFAULT_AGENTS_CONFIG: dict[str, Any] = {
    "mode": "single",
    "max_steps": 4,
    "max_retries": 1,
}


DEFAULT_MULTI_AGENT_CONFIG: dict[str, Any] = {"enabled": False}


DEFAULT_RUNTIME_STATE_CONFIG: dict[str, Any] = {
    "current_view": "chat",
    "selected_experiment_protocol": "",
    "last_workspace_id": "",
    "last_tool_import": {},
}


class ConfigCenter:
    """配置管理中心"""

    def __init__(self, config_path: Path):
        self._config_path = config_path
        self._config: dict[str, Any] = {}
        self._snapshot: dict[str, Any] = {}
        self._loaded_text: str | None = None
        self._load_error: str = ""
        self.reload()

    @property
    def load_error(self) -> bool:
        return bool(self._load_error)

    @property
    def config_path(self) -> Path:
        """配置文件路径。"""
        return self._config_path

    def get(self, key: str, default: Any = None) -> Any:
        """获取配置值，SM_* 环境变量优先"""
        # 检查环境变量覆盖
        env_key = "SM_" + key.upper().replace("-", "_")
        env_value = None if env_key == CONFIG_PATH_ENV else os.environ.get(env_key)
        if env_value is not None:
            return env_value
        return self._config.get(key, default)

    def set(self, key: str, value: Any) -> None:
        """设置配置值（仅修改内存，不自动持久化，需调用 save() 写入文件）"""
        self._config[key] = value

    def save(self) -> None:
        """将内存中的配置持久化到 YAML 文件（不包含 SM_* 环境变量覆盖值）"""
        if self._load_error:
            raise ValueError("Cannot overwrite unreadable configuration; repair and reload it first")
        self._config_path.parent.mkdir(parents=True, exist_ok=True)
        path = self._config_path.resolve()
        with exclusive_writer(path.with_name(f".{path.name}.lock")):
            current_text = read_snapshot(path) if path.exists() else None
            if current_text == self._loaded_text:
                current = self._snapshot
                merged = self._config
            else:
                disk = ConfigCenter(path)
                if disk.load_error:
                    raise ValueError("Cannot overwrite unreadable configuration; repair and reload it first")
                current = disk._config
                current_text = disk._loaded_text
                merged = _merge_sections(self._snapshot, self._config, current)
            if current_text is None or not _same_setting(merged, current):
                current_text = yaml.safe_dump(merged, allow_unicode=True, default_flow_style=False)
                atomic_write(path, current_text.encode("utf-8"))
            secure_config_permissions(path)
            self._loaded_text = current_text
            self._config = merged
            self._snapshot = deepcopy(merged)

    def reload(self) -> None:
        """从磁盘重新读取配置文件，刷新内存中的配置。

        当 TUI/CLI 等外部入口修改了同一配置文件后，Kernel 等长生命周期
        组件应调用此方法确保后续执行使用最新配置。
        """
        self._load_error = ""
        self._config = {}
        self._loaded_text = None
        if self._config_path.exists():
            try:
                self._loaded_text = read_snapshot(self._config_path)
                loaded = yaml.safe_load(self._loaded_text)
                if loaded is None:
                    loaded = {}
                if isinstance(loaded, dict):
                    self._config = loaded
                else:
                    self._load_error = (
                        f"config root must be a mapping: {self._config_path}"
                    )
                    logger.error(
                        "Config reload failed: stage=parse path=%s error=%s",
                        self._config_path,
                        self._load_error,
                    )
            except (yaml.YAMLError, UnicodeError) as exc:
                self._load_error = (
                    f"invalid YAML in config file {self._config_path}: {exc}"
                )
                logger.error(
                    "Config reload failed: stage=parse path=%s error=%s",
                    self._config_path,
                    redact_sensitive(str(exc)),
                )
            except OSError as exc:
                self._load_error = f"cannot read config file {self._config_path}: {exc}"
                logger.error(
                    "Config reload failed: stage=read path=%s error=%s",
                    self._config_path,
                    redact_sensitive(str(exc)),
                )
        self._snapshot = deepcopy(self._config)

    def all(self) -> dict[str, Any]:
        """获取全部配置（合并环境变量覆盖）"""
        result = dict(self._config)
        for env_key, env_val in os.environ.items():
            if env_key.startswith("SM_") and env_key != CONFIG_PATH_ENV:
                config_key = env_key[3:].lower().replace("_", "-")
                result[config_key] = env_val
        return result

    def safe_all(self) -> dict[str, Any]:
        """获取可用于日志、错误、快照和能力输出的脱敏配置。"""
        safe = redact_sensitive(self.all())
        llm = safe.get("llm")
        if isinstance(llm, dict) and "providers" in llm:
            providers = llm["providers"]
            if isinstance(providers, dict):
                llm["providers"] = _redact_llm_providers(providers)
            elif isinstance(providers, list):
                llm["providers"] = [_redact_llm_provider(item) for item in providers]
        return safe

    def diagnostics(self) -> dict[str, Any]:
        """Return a user-shareable diagnostic snapshot for config loading."""
        env_overrides = sorted(key for key in os.environ if key.startswith("SM_"))
        return redact_sensitive(
            {
                "config_path": str(self._config_path),
                "exists": self._config_path.exists(),
                "load_error": self._load_error,
                "env_override_keys": env_overrides,
                "precedence": [
                    "SM_* environment variables",
                    "config file",
                    "code defaults",
                ],
                "config": self.safe_all(),
            }
        )

    def diagnose_llm_config(self) -> dict[str, Any]:
        """Diagnose LLM provider selection and required fields without exposing secrets."""
        providers = self.get_llm_providers(redacted=True)
        raw_providers = self.get_llm_providers(redacted=False)
        current = self.get_llm_runtime_provider_name()
        missing: list[str] = []
        option_error = ""
        if not current:
            missing.append("provider")
        if current and current not in raw_providers:
            missing.append("providers." + current)
        if current and current in raw_providers:
            selected = raw_providers.get(current, {})
            parsed = LLMProviderConfig.from_mapping(current, selected)
            missing.extend(parsed.missing_fields())
            option_error = parsed.option_error
            if parsed.base_url:
                try:
                    validate_base_url(parsed.base_url, parsed.api_format)
                except ValueError as exc:
                    option_error = str(exc)
        return {
            "ok": not self._load_error and not missing and not option_error,
            "option_error": option_error,
            "stage": "config.llm",
            "config_path": str(self._config_path),
            "load_error": redact_sensitive(self._load_error),
            "provider": current,
            "missing": missing,
            "providers": providers,
            "hints": {
                "provider": "Set llm.provider or use supermedicine llm switch <provider>.",
                "base_url": "Set providers.<provider>.base_url or pass --base-url during init/add.",
                "api_key": "Set providers.<provider>.api_key, api_key_env, or a provider API key environment variable.",
                "model": "Set providers.<provider>.model or pass --model during init/add.",
            },
        }

    def get_llm_config(self) -> dict[str, Any]:
        """获取 LLM 配置段；缺失或类型异常时返回空配置。"""
        llm_config = self._config.get("llm", {})
        if not isinstance(llm_config, dict):
            return {}
        return llm_config

    def get_rag_config(self) -> dict[str, Any]:
        """Return mandatory local-first RAG settings without an enable switch."""
        return self._merged_default_section("rag", DEFAULT_RAG_CONFIG)

    def validated_rag_config(self) -> dict[str, Any]:
        """Share numeric limits between status checks, indexing and retrieval."""
        if not isinstance(self.get("rag", {}), dict):
            raise ValueError("rag must be a mapping")
        settings = self.get_rag_config()
        for key, choices in (
            ("provider", {"local", "hybrid", "pubmed"}),
            ("local_backend", {"lexical", "bm25"}),
            ("external_provider", {"pubmed"}),
            ("external_fallback", {"local_only", "error"}),
        ):
            value = str(settings[key]).strip().lower()
            if value not in choices:
                raise ValueError(f"Unsupported rag.{key}")
            settings[key] = value
        timeout = float(str(settings["timeout_seconds"]))
        if not 1 <= timeout <= 120:
            raise ValueError("rag.timeout_seconds must be between 1 and 120")
        settings["timeout_seconds"] = timeout
        for key in ("top_k", "max_context_chars", "chunk_size", "chunk_overlap"):
            settings[key] = int(str(settings[key]))
        minimum = float(str(settings["min_score"]))
        if settings["top_k"] < 1 or settings["max_context_chars"] < 0 or not math.isfinite(minimum) or minimum < 0:
            raise ValueError("Invalid RAG ranking limits")
        if not 0 <= settings["chunk_overlap"] < settings["chunk_size"]:
            raise ValueError("Invalid RAG chunk limits")
        settings["min_score"] = minimum
        return settings

    def get_agents_config(self) -> dict[str, Any]:
        """Return the optional agent executor settings; multi is opt-in."""
        config = self._merged_default_section("agents", DEFAULT_AGENTS_CONFIG)
        mode = str(config.get("mode", "single")).lower()
        if mode not in {"single", "multi"}:
            raise ValueError("agents.mode must be 'single' or 'multi'")
        config["mode"] = mode
        for name, lower in (("max_steps", 1), ("max_retries", 0)):
            value = int(str(config[name]))
            if value < lower:
                raise ValueError(f"agents.{name} must be at least {lower}")
            config[name] = value
        return config

    def get_experiment_guide_config(self) -> dict[str, Any]:
        """获取实验引导配置，缺失用户配置时返回安全默认值。"""
        return self._merged_default_section(
            "experiment_guide", DEFAULT_EXPERIMENT_GUIDE_CONFIG
        )

    def get_log_report_config(self) -> dict[str, Any]:
        """获取日志报告配置，缺失用户配置时返回安全默认值。"""
        return self._merged_default_section("log_report", DEFAULT_LOG_REPORT_CONFIG)

    def get_application_log_config(self) -> dict[str, int]:
        """Return readable application-log settings with a 1 GiB default cap."""

        config = self._merged_default_section(
            "application_log", DEFAULT_APPLICATION_LOG_CONFIG
        )
        try:
            max_total_bytes = int(config.get("max_total_bytes", 0))
        except (TypeError, ValueError) as exc:
            raise ValueError("application_log.max_total_bytes must be an integer") from exc
        if max_total_bytes <= 0:
            raise ValueError("application_log.max_total_bytes must be positive")
        return {"max_total_bytes": max_total_bytes}

    def set_application_log_max_total_bytes(
        self, value: int, *, save: bool = True
    ) -> dict[str, int]:
        """Persist the total historical readable-log size limit."""

        try:
            max_total_bytes = int(value)
        except (TypeError, ValueError) as exc:
            raise ValueError("application log size limit must be an integer") from exc
        if max_total_bytes <= 0:
            raise ValueError("application log size limit must be positive")
        config = self._config.setdefault("application_log", {})
        if not isinstance(config, dict):
            config = {}
            self._config["application_log"] = config
        config["max_total_bytes"] = max_total_bytes
        if save:
            self.save()
        return self.get_application_log_config()

    def get_file_access_config(self) -> dict[str, Any]:
        """Return persisted file access-mode config with conservative defaults."""

        config = self._merged_default_section("file_access", DEFAULT_FILE_ACCESS_CONFIG)
        raw_mode = config.get("mode", AccessMode.CONSERVATIVE.value)
        mode_value: str | AccessMode = (
            raw_mode
            if isinstance(raw_mode, AccessMode)
            else str(raw_mode or AccessMode.CONSERVATIVE.value)
        )
        config["mode"] = normalize_access_mode(mode_value).value
        roots = config.get("authorized_external_roots", [])
        config["authorized_external_roots"] = (
            [str(root) for root in roots] if isinstance(roots, list) else []
        )
        config["full_mode_confirmed"] = config.get("full_mode_confirmed") is True
        if config["mode"] != AccessMode.FULL.value:
            config["full_mode_confirmed"] = False
        return config

    def get_multi_agent_config(self) -> dict[str, bool]:
        """Return the optional multi-agent pipeline configuration."""
        config = self._config.get("multi_agent")
        if isinstance(config, dict) and "enabled" in config:
            return {"enabled": config["enabled"] is True}
        return {"enabled": self.get_agents_config()["mode"] == "multi"}

    def set_multi_agent_enabled(
        self, enabled: bool, *, save: bool = True
    ) -> dict[str, bool]:
        """Enable or disable the full role pipeline with explicit persisted state."""
        if not isinstance(enabled, bool):
            raise ValueError("multi_agent.enabled must be a boolean")
        config = self._config.setdefault("multi_agent", {})
        if not isinstance(config, dict):
            config = {}
            self._config["multi_agent"] = config
        config["enabled"] = enabled
        if save:
            self.save()
        return self.get_multi_agent_config()

    def get_file_access_policy(self, project_root: str | Path) -> AccessModePolicy:
        """Return the unified runtime file-access policy from current config.

        The policy mirrors the persisted mode and authorized external roots.  It
        never elevates privileges; full mode only records explicit user consent
        and still relies on the current process/user permissions enforced by the
        operating system.
        """

        config = self.get_file_access_config()
        return AccessModePolicy(
            project_root=project_root,
            mode=str(config.get("mode") or AccessMode.CONSERVATIVE.value),
            authorized_external_roots=config.get("authorized_external_roots", []),
            full_mode_confirmed=bool(config.get("full_mode_confirmed")),
        )

    def get_permission_mode_label(self) -> str:
        """Return the canonical user-facing permission mode label for CLI/TUI."""

        mode = str(
            self.get_file_access_config().get("mode") or AccessMode.CONSERVATIVE.value
        )
        return "完全访问" if mode == AccessMode.FULL.value else "保守"

    def get_runtime_state(self) -> dict[str, Any]:
        """Return persisted runtime UI/LLM synchronization state with safe defaults."""

        state = self._merged_default_section(
            "runtime_state", DEFAULT_RUNTIME_STATE_CONFIG
        )
        state["current_view"] = _safe_runtime_slug(state.get("current_view"), "chat")
        state["selected_experiment_protocol"] = _safe_runtime_slug(
            state.get("selected_experiment_protocol"), ""
        )
        state["last_workspace_id"] = _safe_runtime_slug(
            state.get("last_workspace_id"), ""
        )
        if not isinstance(state.get("last_tool_import"), dict):
            state["last_tool_import"] = {}
        return state

    def set_runtime_state_value(
        self, key: str, value: Any, *, save: bool = False
    ) -> dict[str, Any]:
        """Update one runtime-state key in the unified config service."""

        state = self._config.setdefault("runtime_state", {})
        if not isinstance(state, dict):
            state = {}
            self._config["runtime_state"] = state
        state[key] = value
        if save:
            self.save()
        return self.get_runtime_state()

    def get_selected_experiment_protocol(self) -> str:
        """Return the persisted experiment protocol selected for LLM context."""

        return str(self.get_runtime_state().get("selected_experiment_protocol") or "")

    def set_selected_experiment_protocol(
        self, protocol_id: str, *, save: bool = False
    ) -> dict[str, Any]:
        """Persist the experiment protocol selected for subsequent LLM context."""

        return self.set_runtime_state_value(
            "selected_experiment_protocol",
            _safe_runtime_slug(protocol_id, ""),
            save=save,
        )

    def get_current_view(self) -> str:
        """Return the persisted TUI view, falling back to chat on corrupt values."""

        return str(self.get_runtime_state().get("current_view") or "chat")

    def set_current_view(self, view_id: str, *, save: bool = False) -> dict[str, Any]:
        """Persist the current TUI view through the shared runtime-state service."""

        return self.set_runtime_state_value(
            "current_view",
            _safe_runtime_slug(view_id, "chat"),
            save=save,
        )

    def record_tool_import_state(
        self,
        *,
        workspace_id: str,
        imported: list[dict[str, Any]],
        save: bool = False,
    ) -> dict[str, Any]:
        """Persist the latest workspace tool import summary for LLM/runtime sync."""

        tool_ids: list[dict[str, str]] = []
        for item in imported:
            tool = item.get("tool") if isinstance(item, dict) else None
            if isinstance(tool, dict):
                tool_ids.append(
                    {
                        "language": str(tool.get("language") or ""),
                        "id": str(tool.get("id") or ""),
                        "name": str(tool.get("name") or ""),
                    }
                )
        return self.set_runtime_state_value(
            "last_tool_import",
            {
                "workspace_id": _safe_runtime_slug(workspace_id, ""),
                "tools": tool_ids,
            },
            save=save,
        )

    def set_file_access_mode(
        self,
        mode: str | AccessMode,
        *,
        explicit_confirmation: bool = False,
    ) -> dict[str, Any]:
        """Persist a runtime file access mode selection in memory.

        Full access mode must be requested through an explicit confirmation flag
        or API.  This method only records intent; it does not elevate process
        privileges or bypass system permissions.
        """

        normalized = normalize_access_mode(mode)
        if normalized == AccessMode.FULL and explicit_confirmation is not True:
            from permission.access_mode import FullAccessConfirmationRequired

            raise FullAccessConfirmationRequired(
                "Full file access mode requires explicit user confirmation."
            )
        config = self._config.setdefault("file_access", {})
        if not isinstance(config, dict):
            config = {}
            self._config["file_access"] = config
        config["mode"] = normalized.value
        config["full_mode_confirmed"] = normalized == AccessMode.FULL
        return self.get_file_access_config()

    def authorize_external_file_access_directory(
        self, path: str | Path
    ) -> dict[str, Any]:
        """Persist an explicitly authorized external directory in memory."""

        root = _normalize_user_directory_path(path)
        if not root.is_dir():
            raise ValueError(f"Authorized external path must be a directory: {root}")
        config = self._config.setdefault("file_access", {})
        if not isinstance(config, dict):
            config = {}
            self._config["file_access"] = config
        roots = config.setdefault("authorized_external_roots", [])
        if not isinstance(roots, list):
            roots = []
            config["authorized_external_roots"] = roots
        root_text = str(root)
        if root_text not in roots:
            roots.append(root_text)
        return self.get_file_access_config()

    def revoke_external_file_access_directory(self, path: str | Path) -> dict[str, Any]:
        """Remove an explicitly authorized external directory from memory."""

        root = _normalize_user_directory_path(path)
        config = self._config.setdefault("file_access", {})
        if not isinstance(config, dict):
            config = {}
            self._config["file_access"] = config
        roots = config.setdefault("authorized_external_roots", [])
        if not isinstance(roots, list):
            roots = []
            config["authorized_external_roots"] = roots
        root_text = str(root)
        config["authorized_external_roots"] = [
            str(item) for item in roots if str(item) != root_text
        ]
        return self.get_file_access_config()

    def _merged_default_section(
        self, key: str, defaults: dict[str, Any]
    ) -> dict[str, Any]:
        """Return a shallow, default-compatible config section merge."""
        value = self.get(key, {})
        result = dict(defaults)
        if isinstance(value, dict):
            result.update(value)
        return result

    def ensure_llm_config(self) -> dict[str, Any]:
        """确保 LLM 配置段存在并返回可变引用。"""
        llm_config = self._config.setdefault("llm", {})
        if not isinstance(llm_config, dict):
            llm_config = {}
            self._config["llm"] = llm_config
        providers = llm_config.setdefault("providers", {})
        if not isinstance(providers, dict):
            llm_config["providers"] = (
                self._normalized_llm_providers() if isinstance(providers, list) else {}
            )
        return llm_config

    def get_llm_providers(self, *, redacted: bool = False) -> dict[str, Any]:
        """列出所有 LLM provider 配置。

        稳定 YAML 格式使用 ``llm.providers`` 映射：
        ``providers.<name>`` 是 provider 名称，配置体内也可显式写
        ``provider`` 以便用户手工复制/调整。为兼容早期或手工编辑的
        YAML，也接受 ``providers`` 为列表，每项通过 ``provider`` 或
        ``name`` 字段声明 provider 名称。
        """
        result = self._normalized_llm_providers()
        return _redact_llm_providers(result) if redacted else result

    def set_llm_provider_config(self, provider: str, values: dict[str, Any]) -> None:
        """新增或覆盖单个 LLM provider 配置（仅修改内存）。"""
        llm_config = self.ensure_llm_config()
        providers = llm_config.setdefault("providers", {})
        if not isinstance(providers, dict):
            providers = {}
            llm_config["providers"] = providers
        providers[provider] = dict(values)

    def delete_llm_provider(self, provider: str) -> bool:
        """删除指定 LLM provider 配置（仅修改内存）。

        如果删除的是当前 provider 或 last_provider，则同时清除对应字段。
        返回是否成功删除（provider 不存在时返回 False）。
        """
        llm_config = self.ensure_llm_config()
        providers = llm_config.get("providers", {})
        if not isinstance(providers, dict):
            return False
        provider_name = str(provider or "").strip().lower()
        if provider_name not in providers:
            return False
        del providers[provider_name]
        if self.get_llm_current_provider_name() == provider_name:
            llm_config["provider"] = ""
        if self.get_llm_last_provider_name() == provider_name:
            llm_config["last_provider"] = ""
        return True

    def set_llm_current_provider(self, provider: str) -> None:
        """设置当前默认 LLM provider（仅修改内存）。"""
        self.ensure_llm_config()["provider"] = provider

    def get_llm_current_provider_name(self) -> str:
        """获取当前默认 LLM provider 名称。"""
        provider = self.get_llm_config().get("provider", "")
        return str(provider or "")

    def set_llm_last_provider(self, provider: str) -> None:
        """保存上次使用/退出时的 LLM provider（仅修改内存）。"""
        self.ensure_llm_config()["last_provider"] = provider

    def get_llm_last_provider_name(self) -> str:
        """获取上次使用/退出时保存的 LLM provider 名称。"""
        provider = self.get_llm_config().get("last_provider", "")
        return str(provider or "")

    def get_llm_runtime_provider_name(self) -> str:
        """获取运行时应使用的 LLM provider 名称。"""
        current_provider = (
            str(self.get_llm_current_provider_name() or "").strip().lower()
        )
        if current_provider:
            return current_provider
        return str(self.get_llm_last_provider_name() or "").strip().lower()

    def get_llm_provider_config(
        self, provider: str | None = None, *, redacted: bool = False
    ) -> dict[str, Any]:
        """获取可注入 LLM Provider 配置。

        默认返回运行时注入所需原始值；日志、错误、测试快照和能力输出必须使用
        ``redacted=True`` 或 ``safe_all()``，避免 API Key 明文外泄。
        """
        providers = self.get_llm_providers()

        provider_name = (
            str(provider or self.get_llm_runtime_provider_name() or "").strip().lower()
        )
        provider_config = providers.get(provider_name, {})
        if not isinstance(provider_config, dict):
            provider_config = {}

        result = dict(provider_config)
        result["provider"] = provider_name
        return _redact_llm_provider(result) if redacted else result

    def _normalized_llm_providers(self) -> dict[str, dict[str, Any]]:
        """Return provider configs normalized from supported YAML shapes."""
        providers = self.get_llm_config().get("providers", {})
        normalized: dict[str, dict[str, Any]] = {}

        items: list[tuple[Any, Any]] = []
        if isinstance(providers, dict):
            items = list(providers.items())
        elif isinstance(providers, list):
            for index, value in enumerate(providers):
                if isinstance(value, dict):
                    name = (
                        value.get("provider")
                        or value.get("name")
                        or value.get("id")
                        or f"provider_{index}"
                    )
                    items.append((name, value))

        for name, value in items:
            provider_name = str(name or "").strip().lower()
            if not provider_name:
                continue
            provider_config = dict(value) if isinstance(value, dict) else {}
            provider_config["provider"] = (
                str(provider_config.get("provider") or provider_name).strip().lower()
            )
            normalized[provider_name] = provider_config
        return normalized


def _redact_llm_providers(providers: dict[str, Any]) -> dict[str, Any]:
    """Redact LLM provider configs, including secret-looking header names."""
    return {
        str(name): _redact_llm_provider(config) for name, config in providers.items()
    }


def _redact_llm_provider(config: Any) -> Any:
    """Return a secret-safe provider config for CLI/log output."""
    if not isinstance(config, dict):
        return redact_sensitive(config)
    safe = redact_sensitive(dict(config))
    for key in ("base_url", "baseURL"):
        if key in config:
            safe[key] = safe_base_url(config[key])
    # "token" is generally sensitive. Only a validated integer limit is public.
    if type(config.get("max_tokens")) is int and config["max_tokens"] > 0:
        safe["max_tokens"] = config["max_tokens"]
    headers = config.get("headers")
    if isinstance(headers, dict):
        safe["headers"] = sanitized_headers(headers)
    return safe


def _safe_runtime_slug(value: Any, default: str) -> str:
    """Normalize persisted runtime-state strings without trusting damaged config."""

    text = str(value or "").strip()
    if not text:
        return default
    allowed = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-.")
    if any(char not in allowed for char in text) or len(text) > 128:
        return default
    return text


def _normalize_user_directory_path(path: str | Path) -> Path:
    """Resolve user-entered directory text with optional shell-style quotes."""

    if isinstance(path, Path):
        return path.expanduser().resolve()
    text = str(path or "").strip()
    if not text:
        return Path(text).resolve()
    try:
        parts = shlex.split(text, posix=False)
    except ValueError:
        parts = []
    if len(parts) == 1:
        text = parts[0]
    if len(text) >= 2 and text[0] == text[-1] and text[0] in {'"', "'"}:
        text = text[1:-1]
    return Path(text).expanduser().resolve()
