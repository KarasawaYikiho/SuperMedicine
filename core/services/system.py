"""Permission, log, diagnostics, and adapter application services."""

from __future__ import annotations

import os
from functools import partial
from pathlib import Path
from typing import Any, Callable, Protocol

from core.config_center import ConfigCenter, resolve_config_path
from core.llm_manager import LLMConfigManager
from core.logs.report import LogReportError, resolve_log_storage_locations
from core.logs.session import (
    ACTIVE_LOG_SURFACE_ENV,
    ApplicationLogError,
    ApplicationLogManager,
    session_module,
)
from core.plugin_registry import PluginRegistry
from core.runtime_capabilities import required_runtime_snapshot
from core.runtime_paths import RuntimePaths
from permission.access_mode import (
    AccessMode,
    FileAccessOperation,
    FullAccessConfirmationRequired,
    normalize_access_mode,
)
from permission.engine import PermissionEngine
from permission.policy import DEFAULT_POLICY_RELATIVE_PATH, PermissionResult

from . import result as _result
from .result import ServiceResult


class PermissionLogSystemService:
    """Own runtime permission configuration and redacted log storage use cases."""

    require_data = staticmethod(
        partial(
            _result._require_data,
            "System service failed",
            {"full_access_confirmation_required": FullAccessConfirmationRequired},
        )
    )
    _meta = staticmethod(partial(_result._service_meta, "permission_log_system"))

    def __init__(
        self,
        project_root: str | Path | None = None,
        *,
        config_path: str | Path | None = None,
        resource_root: str | Path | None = None,
    ) -> None:
        self.project_root = Path(project_root or Path.cwd()).resolve()
        self.resource_root = (
            Path(resource_root).resolve()
            if resource_root is not None
            else RuntimePaths.resolve(project_root=self.project_root).resource_root
        )
        self.config = ConfigCenter(
            Path(config_path) if config_path else resolve_config_path(self.project_root)
        )
        self.logs = ApplicationLogManager(
            self.project_root,
            data_root=self.config.config_path.parent,
            max_total_bytes=self.config.get_application_log_config()[
                "max_total_bytes"
            ],
        )

    def permission_status(self) -> ServiceResult[dict[str, Any]]:
        def action() -> dict[str, Any]:
            data = self.config.get_file_access_config()
            data["config_load_error"] = self.config.diagnostics().get("load_error", "")
            return data

        return self._call("permission_status", action)

    def set_permission_mode(
        self, mode: str, *, explicit_confirmation: bool = False
    ) -> ServiceResult[dict[str, Any]]:
        def action() -> dict[str, Any]:
            normalized = normalize_access_mode(mode)
            data = self.config.set_file_access_mode(
                normalized,
                explicit_confirmation=(
                    explicit_confirmation or normalized != AccessMode.FULL
                ),
            )
            self.config.save()
            return data

        return self._call("set_permission_mode", action)

    def authorize_directory(self, path: str | Path) -> ServiceResult[dict[str, Any]]:
        def action() -> dict[str, Any]:
            data = self.config.authorize_external_file_access_directory(path)
            self.config.save()
            return data

        return self._call("authorize_directory", action)

    def revoke_directory(self, path: str | Path) -> ServiceResult[dict[str, Any]]:
        def action() -> dict[str, Any]:
            data = self.config.revoke_external_file_access_directory(path)
            self.config.save()
            return data

        return self._call("revoke_directory", action)

    def access_decision(
        self, path: str | Path, operation: str = "write"
    ) -> ServiceResult[dict[str, str]]:
        def action() -> dict[str, str]:
            decision = self.config.get_file_access_policy(self.project_root).decide(
                path, FileAccessOperation(operation)
            )
            return {
                "status": decision.status.value,
                "mode": decision.mode.value,
                "reason": decision.reason,
                "path": str(decision.path),
                "helper": decision.helper,
            }

        return self._call("access_decision", action)

    def set_current_view(self, view_id: str) -> ServiceResult[str]:
        def action() -> str:
            self.config.set_current_view(view_id, save=True)
            return view_id

        return self._call("set_current_view", action)

    def config_diagnostics(self) -> ServiceResult[dict[str, Any]]:
        return self._call("config_diagnostics", self.config.diagnostics)

    def application_status(self) -> ServiceResult[dict[str, Any]]:
        """Return the shared lightweight status used by Web and desktop clients."""

        def action() -> dict[str, Any]:
            from core import API_VERSION
            from core.services.execution import LLMService

            provider_result = LLMService(
                self.project_root, config_path=self.config.config_path
            ).show_provider()
            provider = (
                provider_result.data
                if provider_result.ok and isinstance(provider_result.data, dict)
                else {}
            )
            runtime = required_runtime_snapshot(
                self.project_root,
                config_path=self.config.config_path,
                resource_root=self.resource_root,
            )
            return {
                "version": API_VERSION,
                "project_dir": str(self.project_root),
                "config_initialized": self.config.config_path.exists(),
                "plugin_count": len(
                    PluginRegistry(
                        self.resource_root / "plugins", allow_package_fallback=False
                    ).discover()
                ),
                "llm_provider": provider.get("provider", "未配置") if provider else "未配置",
                "required_runtime": runtime,
                "ok": bool(runtime["harness"]["healthy"])
                and bool(runtime["rag"]["healthy"]),
            }

        return self._call("application_status", action)

    def system_diagnostics(self) -> ServiceResult[dict[str, Any]]:
        """Aggregate secret-safe config, LLM, audit, and log diagnostics."""

        def action() -> dict[str, Any]:
            manager = LLMConfigManager(self.config, restore_on_startup=False)
            storage = resolve_log_storage_locations(
                self.project_root, data_root=self.config.config_path.parent
            )
            config_diag = self.config.diagnostics()
            llm_diag = manager.diagnostics()
            runtime = required_runtime_snapshot(
                self.project_root,
                config_path=self.config.config_path,
                resource_root=self.resource_root,
            )
            database_path = self.config.config_path.parent / "data.db"
            result: dict[str, Any] = {
                "ok": bool(config_diag.get("exists"))
                and bool(llm_diag.get("ok"))
                and bool(runtime["harness"]["healthy"])
                and bool(runtime["rag"]["healthy"]),
                "stage": "diagnose",
                "project_dir": str(self.project_root),
                "config": config_diag,
                "llm": llm_diag,
                "audit": {
                    "path": str(storage.audit_file),
                    "exists": storage.audit_file.exists(),
                    "writable_parent": storage.audit_file.parent.exists(),
                },
                "log_storage": {
                    **self.logs.storage_info(),
                    "exists": self.logs.log_dir.is_dir(),
                    "writable_parent": self.logs.log_dir.parent.is_dir()
                    and os.access(self.logs.log_dir.parent, os.W_OK),
                },
                "database": {
                    "path": str(database_path),
                    "exists": database_path.is_file(),
                    "writable_parent": database_path.parent.is_dir()
                    and os.access(database_path.parent, os.W_OK),
                    "persistence": "required",
                    "ephemeral_fallback": False,
                },
                "required_runtime": runtime,
                "commands": {
                    "init": "set provider API key env var first, then run: supermedicine init --provider <name> --base-url <url> --model <model>",
                    "llm_list": "supermedicine llm list",
                    "llm_switch": "supermedicine llm switch <provider>",
                    "tui_dry_run": "supermedicine tui --dry-run",
                    "uninstall_dry_run": "python uninstall_entry.py --dry-run",
                },
            }
            return result

        return self._call("system_diagnostics", action)

    def runtime_state(self) -> ServiceResult[dict[str, Any]]:
        return self._call("runtime_state", self.config.get_runtime_state)

    def set_runtime_state_value(
        self, key: str, value: Any
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "set_runtime_state_value",
            lambda: self.config.set_runtime_state_value(key, value, save=True),
        )

    def plugin_capabilities(self) -> ServiceResult[dict[str, dict[str, Any]]]:
        def action() -> dict[str, dict[str, Any]]:
            registry = PluginRegistry(
                self.resource_root / "plugins", allow_package_fallback=False
            )
            return {
                meta.name: {
                    "enabled": True,
                    "provides": [
                        item.get("id") if isinstance(item, dict) else str(item)
                        for item in meta.provides
                    ],
                }
                for meta in registry.discover()
            }

        return self._call("plugin_capabilities", action)

    def multi_agent_status(self) -> ServiceResult[dict[str, bool]]:
        return self._call("multi_agent_status", self.config.get_multi_agent_config)

    def set_multi_agent_enabled(self, enabled: bool) -> ServiceResult[dict[str, bool]]:
        return self._call(
            "set_multi_agent_enabled",
            lambda: self.config.set_multi_agent_enabled(enabled, save=True),
        )

    def settings(self) -> ServiceResult[dict[str, Any]]:
        """Return every persisted user-facing setting in one safe payload."""

        def action() -> dict[str, Any]:
            llm = LLMConfigManager(
                self.config, restore_on_startup=False
            ).diagnostics()
            return {
                "application_log": self.config.get_application_log_config(),
                "agents": self.config.get_agents_config(),
                "multi_agent": self.config.get_multi_agent_config(),
                "permission": self.config.get_file_access_config(),
                "rag": self.config.get_rag_config(),
                "experiment_guide": self.config.get_experiment_guide_config(),
                "llm": llm,
            }

        return self._call("settings", action)

    def set_application_log_limit(
        self, max_total_bytes: int
    ) -> ServiceResult[dict[str, Any]]:
        """Persist and immediately apply the readable-log directory cap."""

        def action() -> dict[str, Any]:
            config = self.config.set_application_log_max_total_bytes(
                max_total_bytes,
                save=True,
            )
            self.logs.max_total_bytes = config["max_total_bytes"]
            removed = self.logs.prune()
            return {
                **config,
                "removed_logs": removed,
                "storage": self.logs.storage_info(),
            }

        return self._call("set_application_log_limit", action)

    def write_log(
        self, message: str, *, session_id: str | None = None
    ) -> ServiceResult[dict[str, Any]]:
        if not isinstance(message, str) or not message.strip():
            return ServiceResult.failure(
                "message_required",
                "log message must not be empty",
                meta=self._meta("write_log"),
            )
        try:
            module = session_module(session_id) if session_id is not None else "manual"
        except ApplicationLogError as exc:
            return ServiceResult.failure("invalid_log_session", str(exc), meta=self._meta("write_log"))
        return self._call(
            "write_log",
            lambda: self.logs.append(
                message,
                severity="INFO",
                surface=os.environ.get(ACTIVE_LOG_SURFACE_ENV) or "SERVICE",
                module=module,
            ),
        )

    def list_logs(self, *, names_only: bool = False) -> ServiceResult[list[dict[str, Any]]]:
        return self._call("list_logs", lambda: self.logs.list(names_only=names_only))

    def show_log(self, file_name: str) -> ServiceResult[dict[str, Any]]:
        return self._call("show_log", lambda: self.logs.show(file_name))

    def log_storage(
        self, *, file_name: str | None = None, session_id: str | None = None
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "log_storage",
            lambda: self.logs.storage_info(file_name=file_name, session_id=session_id),
        )

    def list_log_entries(
        self, *, file_name: str | None = None, session_id: str | None = None
    ) -> ServiceResult[list[dict[str, Any]]]:
        return self._call(
            "list_log_entries",
            lambda: self.logs.list_entries(file_name=file_name, session_id=session_id),
        )

    def log_statistics(
        self, entries: list[dict[str, Any]]
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "log_statistics", lambda: self.logs.statistics_for_entries(entries)
        )

    def follow_log_snapshot(self, **kwargs: Any) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "follow_log_snapshot", lambda: self.logs.follow_snapshot(**kwargs)
        )

    def _call(self, operation: str, action: Callable[[], Any]) -> ServiceResult[Any]:
        try:
            return ServiceResult.success(action(), meta=self._meta(operation))
        except FullAccessConfirmationRequired as exc:
            return ServiceResult.failure(
                "full_access_confirmation_required",
                str(exc),
                meta=self._meta(operation),
            )
        except (ValueError, OSError, LogReportError, ApplicationLogError) as exc:
            return ServiceResult.failure(
                "system_error", str(exc), meta=self._meta(operation)
            )
        except Exception as exc:
            return ServiceResult.failure(
                "internal_error",
                _result._safe_internal_message(exc, "System service failed"),
                meta=self._meta(operation),
            )


class PermissionChecker(Protocol):
    def check(
        self,
        agent_id: str,
        action: str,
        resource: str,
        context: dict[str, Any] | None = None,
    ) -> PermissionResult: ...


class AdapterService:
    """Own canonical permission loading and decisions for every adapter host."""

    def __init__(
        self,
        project_root: str | Path | None = None,
        permission_engine: PermissionChecker | None = None,
    ) -> None:
        self.project_root = Path(project_root or Path.cwd()).resolve()
        self._permission_engine = permission_engine

    @property
    def policy_path(self) -> Path:
        return self.project_root / DEFAULT_POLICY_RELATIVE_PATH

    def authorize(
        self,
        *,
        adapter: str,
        agent_id: str,
        action: str,
        resource: str,
        context: dict[str, Any] | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        try:
            engine = self._permission_engine or self._load_permission_engine()
            decision = engine.check(
                agent_id,
                action,
                resource,
                context={
                    "adapter": adapter,
                    "policy_path": str(self.policy_path),
                    **(context or {}),
                },
            )
            return ServiceResult.success(
                {"allowed": decision == PermissionResult.ALLOWED},
                meta={"service": "adapter", "operation": "authorize"},
            )
        except Exception as exc:
            return ServiceResult.failure(
                "permission_engine_unavailable",
                _result._safe_internal_message(exc, "Permission service unavailable"),
                details={"policy_path": str(self.policy_path)},
                meta={"service": "adapter", "operation": "authorize"},
            )

    def _load_permission_engine(self) -> PermissionChecker:
        policy_dir = self.policy_path.parent
        self._permission_engine = PermissionEngine(
            policy_dir, policy_dir / "audit.jsonl"
        )
        return self._permission_engine
