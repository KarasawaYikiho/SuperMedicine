"""LLM, agent, and harness application services."""

from __future__ import annotations

from functools import partial
from pathlib import Path
from typing import Any, Callable

from core.config_center import ConfigCenter, ConfigConflictError, resolve_config_path
from core.dialog_history import DialogHistoryPrivacyError, DialogHistoryStore
from core.llm_manager import LLMConfigManager
from core.llm_providers.config import LLMProviderConfig, is_credential_header, is_local_endpoint, validate_base_url
from core.workspace import WorkspaceError

from . import result as _result
from .result import ServiceResult


class LLMService:
    _meta = staticmethod(partial(_result._service_meta, "llm"))

    def __init__(
        self,
        project_root: str | Path | None = None,
        *,
        config_path: str | Path | None = None,
        restore_on_startup: bool = False,
    ) -> None:
        self.project_root = Path(project_root) if project_root else Path.cwd()
        self.config = ConfigCenter(
            Path(config_path) if config_path else resolve_config_path(self.project_root)
        )
        self.manager = LLMConfigManager(
            self.config, restore_on_startup=restore_on_startup
        )

    @staticmethod
    def provider_values(
        *,
        api_format: str | None = None,
        base_url: str | None = None,
        api_key: str | None = None,
        api_key_env: str | None = None,
        model: str | None = None,
        timeout: float | None = None,
        temperature: float | None = None,
        max_tokens: int | None = None,
        top_p: float | None = None,
        headers: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        """Build the persisted values for an LLM provider."""
        values: dict[str, Any] = {
            key: value
            for key, value in {
                "api_format": api_format,
                "base_url": base_url,
                "api_key": api_key,
                "api_key_env": api_key_env,
                "model": model,
                "timeout": timeout,
                "temperature": temperature,
                "max_tokens": max_tokens,
                "top_p": top_p,
            }.items()
            if value is not None
        }
        if headers:
            values["headers"] = headers
        return values

    def add_provider(
        self,
        provider: str,
        values: dict[str, Any],
        *,
        set_current: bool = False,
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "add_provider",
            request_id,
            lambda: self.manager.add_provider(
                provider, values, set_current=set_current
            ),
        )

    def save_provider(
        self, provider: str, values: dict[str, Any], *, set_current: bool, clear_api_key: bool,
    ) -> ServiceResult[dict[str, Any]]:
        """Require a credential decision when an interactive edit changes the destination."""
        values = dict(values)
        name = provider.strip().lower()
        previous = self.config.get_llm_providers().get(name)
        if "baseURL" in values:
            if "base_url" in values and values["base_url"] != values["baseURL"]:
                return ServiceResult.failure("invalid_base_url", "模型服务地址不一致。")
            values["base_url"] = values.pop("baseURL")
        if clear_api_key:
            headers = values.get("headers")
            has_auth = isinstance(headers, dict) and any(v and is_credential_header(k) for k, v in headers.items())
            if values.get("api_key") or values.get("api_key_env") or has_auth:
                return ServiceResult.failure("invalid_provider_options", "请勿同时填写和清除密钥。")
            values.update(api_key="", api_key_env="")
        if not previous and not values.get("api_key"):
            # A newly entered Web destination has no implicit grant to use
            # a provider's machine-wide environment credential.
            values.setdefault("api_key_env", "")
        if previous:
            prior = LLMProviderConfig.from_mapping(name, previous)
            fmt = values.get("api_format", prior.api_format)
            endpoint = values.get("base_url", prior.base_url)
            if not isinstance(fmt, str) or not isinstance(endpoint, str):
                return ServiceResult.failure("invalid_provider_options", "模型配置格式无效。")
            if endpoint:
                try:
                    target = validate_base_url(endpoint, fmt)
                except ValueError:
                    return ServiceResult.failure("invalid_base_url", "请检查模型服务地址。")
                try:
                    old = validate_base_url(prior.base_url, prior.api_format)
                except ValueError:
                    old = ""
                if target != old or fmt != prior.api_format:
                    replaced = any(str(values.get(k) or "").strip() for k in ("api_key", "api_key_env"))
                    if (prior.api_key or previous.get("api_key_env") or prior.headers) and not (replaced or clear_api_key):
                        return ServiceResult.failure(
                            "credential_change_required", "服务地址或接口已更改，请重新填写密钥或确认清除。",
                        )
                    values.setdefault("model", prior.model)
                    values.setdefault("api_format", prior.api_format)
                    values.setdefault("headers", {})
                    if not replaced:
                        values.setdefault("api_key_env", "")
                    values["base_url"] = target
                else:
                    # The request may include a complete route or a trailing slash.
                    # Keep credential handling identical to an omitted, unchanged URL.
                    values.pop("base_url", None)
            if "headers" not in values and (clear_api_key or values.get("api_key") or values.get("api_key_env")):
                # A retained Authorization header would override the replacement key.
                values["headers"] = {
                    key: value for key, value in prior.headers.items() if not is_credential_header(key)
                }
        return self.add_provider(provider, values, set_current=set_current)

    def list_providers(
        self, *, request_id: str | None = None
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "list_providers",
            request_id,
            lambda: {
                "current_provider": self.config.get_llm_current_provider_name(),
                "last_provider": self.config.get_llm_last_provider_name(),
                "providers": self.manager.list_providers(redacted=True),
            },
        )

    def show_provider(
        self, provider: str | None = None, *, request_id: str | None = None, include_status: bool = False,
    ) -> ServiceResult[dict[str, Any]]:
        def details() -> dict[str, Any]:
            name = provider or self.config.get_llm_runtime_provider_name()
            public = self.manager.get_provider(name, redacted=True)
            if public and include_status:
                model = LLMProviderConfig.from_mapping(name, self.config.get_llm_provider_config(name))
                protected = any(v and is_credential_header(k) for k, v in model.headers.items())
                public.update(has_api_key=bool(model.api_key or protected), remote=not is_local_endpoint(model.base_url))
                if "baseURL" in public and "base_url" not in public:
                    public["base_url"] = public["baseURL"]
            return public

        return self._call("show_provider", request_id, details)

    def switch_provider(
        self, provider: str, *, request_id: str | None = None
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "switch_provider",
            request_id,
            lambda: self.manager.switch_provider(provider, save=True),
        )

    def delete_provider(
        self, provider: str, *, request_id: str | None = None
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "delete_provider",
            request_id,
            lambda: self.manager.delete_provider(provider, save=True),
        )

    def save_exit_state(
        self, provider: str | None = None, *, request_id: str | None = None
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "save_exit_state",
            request_id,
            lambda: self.manager.save_exit_state(provider, save=True),
        )

    def validate_provider(self, provider: str) -> ServiceResult[dict[str, Any]]:
        error = self.manager.validate_provider(provider)
        if error is None:
            return ServiceResult.success(
                {"provider": provider, "valid": True},
                meta=self._meta("validate_provider"),
            )
        return self._manager_result(error, "validate_provider", None)

    @staticmethod
    def legacy_result(result: ServiceResult[Any]) -> Any:
        """Return the pre-service CLI/TUI result shape during migration."""
        if result.ok:
            return result.data
        error = result.error
        if error is not None:
            details = dict(error.details)
            provider = details.pop("provider", None)
            legacy_error: dict[str, Any] = {
                "code": error.code,
                "message": error.message,
            }
            if provider:
                legacy_error["provider"] = provider
            if details:
                legacy_error["details"] = details
            return {"ok": False, "error": legacy_error}
        return {
            "ok": False,
            "error": {
                "code": "service_error",
                "message": "LLM service failed",
            },
        }

    def _call(
        self,
        operation: str,
        request_id: str | None,
        action: Any,
    ) -> ServiceResult[dict[str, Any]]:
        try:
            raw = action()
        except ConfigConflictError as exc:
            self.config.reload()
            return ServiceResult.failure(
                "config_conflict", str(exc), request_id=request_id, meta=self._meta(operation)
            )
        except Exception as exc:
            return ServiceResult.failure(
                "internal_error",
                _result._safe_internal_message(exc, "LLM service failed"),
                request_id=request_id,
                meta=self._meta(operation),
            )
        return self._manager_result(raw, operation, request_id)

    def _manager_result(
        self,
        raw: dict[str, Any],
        operation: str,
        request_id: str | None,
    ) -> ServiceResult[dict[str, Any]]:
        if raw.get("ok") is not False:
            return ServiceResult.success(
                raw, request_id=request_id, meta=self._meta(operation)
            )
        error_value = raw.get("error")
        raw_error: dict[str, Any] = error_value if isinstance(error_value, dict) else {}
        details = dict(raw_error.get("details") or {})
        if raw_error.get("provider"):
            details.setdefault("provider", raw_error["provider"])
        return ServiceResult.failure(
            str(raw_error.get("code") or "llm_error"),
            str(raw_error.get("message") or "LLM operation failed"),
            request_id=request_id,
            details=details,
            meta=self._meta(operation),
        )


class AgentHarnessService:
    """Own user-facing agent/harness summaries without raw conversation storage."""

    require_data = staticmethod(
        partial(_result._require_data, "Agent/harness service failed", {})
    )
    _meta = staticmethod(partial(_result._service_meta, "agent_harness"))

    def __init__(self, project_root: str | Path | None = None) -> None:
        self.history = DialogHistoryStore(project_root)

    def append_dialog_event(
        self,
        workspace_id: str,
        *,
        event: str,
        summary: str,
        metadata: dict[str, Any] | None = None,
        session_id: str = "default",
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "append_dialog_event",
            lambda: self.history.append_event(
                workspace_id,
                event=event,
                summary=summary,
                metadata=metadata,
                session_id=session_id,
            ).to_dict(),
        )

    def list_dialog_events(
        self, workspace_id: str, *, session_id: str = "default"
    ) -> ServiceResult[list[dict[str, Any]]]:
        return self._call(
            "list_dialog_events",
            lambda: [
                event.to_dict()
                for event in self.history.load_events(
                    workspace_id, session_id=session_id
                )
            ],
        )

    def _call(self, operation: str, action: Callable[[], Any]) -> ServiceResult[Any]:
        try:
            return ServiceResult.success(action(), meta=self._meta(operation))
        except (DialogHistoryPrivacyError, WorkspaceError, ValueError, OSError) as exc:
            return ServiceResult.failure(
                "agent_harness_error", str(exc), meta=self._meta(operation)
            )
        except Exception as exc:
            return ServiceResult.failure(
                "internal_error",
                _result._safe_internal_message(exc, "Agent/harness service failed"),
                meta=self._meta(operation),
            )
