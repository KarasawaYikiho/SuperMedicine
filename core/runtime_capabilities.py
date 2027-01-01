"""Mandatory Harness/RAG runtime capability validation."""

from __future__ import annotations

import ast
from dataclasses import dataclass, field, replace
from functools import lru_cache
from pathlib import Path
from typing import Any

from core.config_center import ConfigCenter
from core.plugin_registry import PluginRegistry


REQUIRED_RUNTIME_PLUGINS: dict[str, frozenset[str]] = {
    "harness-core": frozenset(
        {
            "harness.runtime.health",
            "harness.integration.checkpoint",
            "harness.integration.checkpoint_all",
            "harness.monitor.permission_audit",
            "harness.monitor.denied_actions",
            "harness.monitor.anomaly",
            "harness.monitor.performance",
            "harness.monitor.failure_patterns",
        }
    ),
    "rag-interface": frozenset(
        {"rag.query", "rag.context.store", "rag.context.retrieve"}
    ),
}


class RuntimeInvariantError(RuntimeError):
    """A stable, serializable failure for a mandatory runtime invariant."""

    def __init__(self, code: str, message: str, details: dict[str, Any]) -> None:
        super().__init__(message)
        self.code = code
        self.details = details

    def to_dict(self) -> dict[str, Any]:
        return {
            "code": self.code,
            "message": str(self),
            "details": dict(self.details),
        }


@dataclass(frozen=True)
class RuntimeCapabilities:
    """Immutable health snapshot shared by runtime entry points."""

    harness_required: bool = True
    rag_required: bool = True
    agent_mode: str = "single"
    rag_index: str = ""
    healthy: bool = True
    diagnostics: tuple[dict[str, Any], ...] = field(default_factory=tuple)

    def to_dict(self) -> dict[str, Any]:
        return {
            "harness": {
                "required": self.harness_required,
                "healthy": self.healthy,
                "disable_supported": False,
            },
            "rag": {
                "required": self.rag_required,
                "healthy": self.healthy,
                "disable_supported": False,
                "index": self.rag_index,
            },
            "agents": {
                "mode": self.agent_mode,
                "multi_available": True,
            },
            "diagnostics": [dict(item) for item in self.diagnostics],
        }


@lru_cache(maxsize=16)
def _validate_entry(source: str, filename: str) -> None:
    """Reject missing entry points without running plugins during discovery."""
    tree = ast.parse(source, filename)
    compile(tree, filename, "exec")
    # Required entries can declare, decorate, alias or re-export execute.
    # Never import an arbitrary project file just to display status.
    # Only module bindings are visible to the runner. A later assignment or
    # deletion can shadow a function declared earlier in the module.
    for node in reversed(tree.body):
        if isinstance(node, ast.FunctionDef) and node.name in {"execute", "__getattr__"}:
            return
        if isinstance(node, ast.ImportFrom):
            if any((alias.asname or alias.name) in {"execute", "*"} for alias in node.names):
                return
        if isinstance(node, ast.Delete):
            if any(isinstance(t, ast.Name) and t.id == "execute" for t in node.targets):
                break
        if isinstance(node, (ast.Assign, ast.AnnAssign)) and node.value is not None:
            targets = node.targets if isinstance(node, ast.Assign) else [node.target]
            if any(isinstance(t, ast.Name) and t.id == "execute" for t in targets):
                if isinstance(node.value, (ast.Constant, ast.List, ast.Dict, ast.Set, ast.Tuple)):
                    break
                return
    raise ValueError("Required plugin has no execute entry point")


def validate_required_plugins(
    registry: PluginRegistry, config_path: Path | None = None, *, config: ConfigCenter | None = None,
) -> RuntimeCapabilities:
    """Ensure mandatory plugin manifests, entries, and actions are available."""
    diagnostics = list(registry.diagnostics())
    duplicate = next(
        (
            item
            for item in diagnostics
            if item.get("code") == "duplicate_plugin_name"
            and item.get("plugin") in REQUIRED_RUNTIME_PLUGINS
        ),
        None,
    )
    if duplicate is not None:
        raise RuntimeInvariantError(
            "duplicate_plugin_name",
            f"Required runtime plugin name is duplicated: {duplicate['plugin']}",
            {"plugin": duplicate["plugin"]},
        )
    for plugin_name, required_actions in REQUIRED_RUNTIME_PLUGINS.items():
        meta = registry.get_meta(plugin_name)
        plugin = registry.get(plugin_name)
        if meta is None or plugin is None:
            raise RuntimeInvariantError(
                "required_plugin_missing",
                f"Required runtime plugin is unavailable: {plugin_name}",
                {"plugin": plugin_name},
            )
        if not meta.required or meta.disable_supported or meta.language != "python":
            raise RuntimeInvariantError(
                "required_plugin_manifest_invalid",
                f"Required runtime plugin manifest is not mandatory: {plugin_name}",
                {
                    "plugin": plugin_name,
                    "required": meta.required,
                    "disable_supported": meta.disable_supported,
                },
            )
        entry_path = plugin.plugin_dir / meta.entry
        if not entry_path.is_file():
            raise RuntimeInvariantError(
                "required_plugin_entry_missing",
                f"Required runtime plugin entry is unavailable: {plugin_name}",
                {"plugin": plugin_name, "entry": meta.entry},
            )
        try:
            _validate_entry(entry_path.read_text(encoding="utf-8"), str(entry_path))
        except (OSError, SyntaxError, ValueError) as exc:
            raise RuntimeInvariantError(
                "required_plugin_import_error",
                f"Required runtime plugin entry cannot be imported: {plugin_name}",
                {"plugin": plugin_name, "reason": type(exc).__name__},
            ) from exc
        provided_actions = {
            str(item.get("id"))
            for item in meta.provides
            if isinstance(item, dict) and item.get("id")
        }
        missing_actions = sorted(required_actions - provided_actions)
        if missing_actions:
            raise RuntimeInvariantError(
                "required_plugin_action_missing",
                f"Required runtime plugin actions are unavailable: {plugin_name}",
                {"plugin": plugin_name, "actions": missing_actions},
            )
    if config is None and config_path is not None:
        config = ConfigCenter(Path(config_path))
    if config is not None:
        if config.load_error:
            raise RuntimeInvariantError(
                "config_unreadable", "Cannot read runtime configuration; repair and retry.", {}
            )
        for section in ("harness", "rag"):
            values = config.get(section)
            if isinstance(values, dict) and values.get("enabled") is False:
                diagnostics.append(
                    {
                        "code": "invalid_disable_request",
                        "plugin": section,
                        "message": f"{section}.enabled=false is ignored",
                    }
                )
    return RuntimeCapabilities(diagnostics=tuple(diagnostics))


def required_runtime_snapshot(
    project_dir: Path,
    *,
    config_path: Path | None = None,
    resource_root: Path | None = None,
    config: ConfigCenter | None = None,
    registry: PluginRegistry | None = None,
) -> dict[str, Any]:
    """Check the same configuration and bundled plugin tree used for execution."""
    from core.runtime_paths import RuntimePaths
    from plugins.rag.providers import LocalRAGProvider

    paths = RuntimePaths.resolve(project_root=project_dir, config_path=config_path)
    config_path = paths.config_path
    config = config or ConfigCenter(config_path)
    if registry is None:
        registry = PluginRegistry(
            (resource_root or paths.resource_root) / "plugins", allow_package_fallback=False
        )
        registry.discover()
    try:
        capabilities = validate_required_plugins(registry, config=config)
        try:
            agent_mode = "multi" if config.get_multi_agent_config()["enabled"] else "single"
            config.get_agents_config()
        except (ValueError, TypeError, OverflowError) as exc:
            raise RuntimeInvariantError(
                "agent_config_invalid", "Invalid agent configuration.", {}
            ) from exc
    except RuntimeInvariantError as exc:
        return {
            "harness": {
                "required": True,
                "healthy": False,
                "disable_supported": False,
            },
            "rag": {
                "required": True,
                "healthy": False,
                "disable_supported": False,
                "index": "",
            },
            "agents": {"mode": "single", "multi_available": True},
            "diagnostics": [exc.to_dict()],
        }
    index = config_path.parent / "rag" / "local"
    snapshot = replace(
        capabilities, agent_mode=agent_mode, rag_index=str(index)
    ).to_dict()
    # A status request must not initialize storage or repair a malformed index.
    try:
        config.validated_rag_config()
    except (ValueError, TypeError, OverflowError):
        snapshot["rag"]["healthy"] = False
        snapshot["diagnostics"].append({"code": "rag_config_invalid"})
    try:
        LocalRAGProvider.validate_existing_index(index)
    except (OSError, TypeError, ValueError) as exc:
        snapshot["rag"]["healthy"] = False
        snapshot["diagnostics"].append({
            "code": "rag_index_corrupt", "reason": type(exc).__name__,
        })
    return snapshot
