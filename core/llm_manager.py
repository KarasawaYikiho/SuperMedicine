"""集中式 LLM 配置管理服务。"""

from __future__ import annotations

import logging
from typing import Any

from core.config_center import ConfigCenter
from core.llm_client import LLMClient, TrackedLLMClient, create_llm_client
from core.llm_providers.config import LLMProviderConfig, provider_options, validate_base_url
from permission.redaction import redact_sensitive
from core.token_tracker import TokenTracker


logger = logging.getLogger(__name__)


class LLMConfigManager:
    """管理 LLM providers、当前默认 provider 与启动恢复状态。"""

    REQUIRED_FIELDS = LLMProviderConfig.REQUIRED_FIELDS
    SETUP_HINT = (
        "Configure LLM before running this task via install.py --init, "
        ".supermedicine/config.yaml, supermedicine llm add/switch CLI, or the TUI LLM screen."
    )

    def __init__(self, config_center: ConfigCenter, *, restore_on_startup: bool = True):
        self._config = config_center
        if restore_on_startup:
            self.restore_startup_provider()

    def list_providers(self, *, redacted: bool = True) -> dict[str, Any]:
        """列出 provider 配置；默认脱敏。"""
        logger.info(
            "LLM manager list_providers: stage=config path=%s redacted=%s",
            self._config.config_path,
            redacted,
        )
        return self._config.get_llm_providers(redacted=redacted)

    def diagnostics(self) -> dict[str, Any]:
        """Return actionable, secret-safe diagnostics for LLM configuration."""
        diagnostic = self._config.diagnose_llm_config()
        current = str(diagnostic.get("provider") or "")
        if current:
            validation_error = self.validate_provider(current)
            if validation_error is not None:
                diagnostic["ok"] = False
                diagnostic["validation_error"] = validation_error["error"]
        return redact_sensitive(diagnostic)

    def add_provider(
        self,
        provider: str,
        values: dict[str, Any],
        *,
        set_current: bool = False,
        save: bool = True,
    ) -> dict[str, Any]:
        """添加或更新 provider 配置，可选设为当前默认。"""
        provider_name = self._normalize_provider(provider)
        if not provider_name:
            return self._error("missing_provider", "LLM provider name is required")
        logger.info(
            "LLM manager add_provider: stage=config provider=%s path=%s",
            provider_name,
            self._config.config_path,
        )

        values = dict(values)
        if "baseURL" in values:
            if "base_url" in values and values["base_url"] != values["baseURL"]:
                return self._error("invalid_base_url", "Conflicting BaseURL values")
            values["base_url"] = values.pop("baseURL")
        for key in ("base_url", "api_key", "api_key_env", "model", "api_format"):
            if key in values and not isinstance(values[key], str):
                return self._error("invalid_provider_options", f"{key} must be a string")
        if values.get("base_url"):
            try:
                values["base_url"] = validate_base_url(values["base_url"])
            except ValueError as exc:
                return self._error("invalid_base_url", str(exc), provider=provider_name)
        existing = self._config.get_llm_providers().get(provider_name, {})
        # Retain omitted options for partial edits, but never carry existing
        # credentials or headers over to a different endpoint.
        if "base_url" in values and values["base_url"] != existing.get("base_url"):
            existing = {}
        config_values = {**existing, **values}
        # Responses names the same output limit differently. A partial edit
        # replaces its previous spelling. Two options in one request still fail.
        if "max_output_tokens" in values and "max_tokens" not in values:
            config_values.pop("max_tokens", None)
        if "max_tokens" in values and "max_output_tokens" not in values:
            config_values.pop("max_output_tokens", None)
        if values.get("api_key_env") and not values.get("api_key"):
            config_values.pop("api_key", None)
        if values.get("api_key") and not values.get("api_key_env"):
            config_values.pop("api_key_env", None)
        config_values.setdefault("api_format", config_values.get("format") or self._default_api_format(provider_name))
        config_values["api_format"] = str(config_values["api_format"]).strip().lower()
        config_values["provider"] = provider_name
        if config_values.get("base_url"):
            try:
                config_values["base_url"] = validate_base_url(
                    config_values["base_url"], config_values["api_format"],
                )
            except ValueError as exc:
                return self._error("invalid_base_url", str(exc), provider=provider_name)
        try:
            config_values.update(provider_options(config_values, config_values["api_format"]))
            config_values.pop("max_output_tokens", None)
        except ValueError as exc:
            return self._error("invalid_provider_options", str(exc), provider=provider_name)
        headers = config_values.get("headers", {})
        if not isinstance(headers, dict) or any(
            not isinstance(k, str) or not isinstance(v, str) for k, v in headers.items()
        ):
            return self._error("invalid_provider_options", "headers must map names to strings")
        if set_current or provider_name == self._config.get_llm_runtime_provider_name():
            error = self.validate_provider(provider_name, config_values)
            if error:
                return error
        self._config.set_llm_provider_config(provider_name, config_values)
        if set_current:
            self._config.set_llm_current_provider(provider_name)
            self._config.set_llm_last_provider(provider_name)
        if save:
            self._config.save()
        return {"ok": True, "provider": self.get_provider(provider_name, redacted=True)}

    def delete_provider(self, provider: str, *, save: bool = True) -> dict[str, Any]:
        """删除指定 provider 配置；如果该 provider 是当前默认则清除。"""
        provider_name = self._normalize_provider(provider)
        if not provider_name:
            return self._error("missing_provider", "LLM provider name is required")
        logger.info(
            "LLM manager delete_provider: stage=config provider=%s path=%s",
            provider_name,
            self._config.config_path,
        )
        if not self._provider_exists(provider_name):
            return self._error(
                "provider_not_found",
                f"LLM provider not found: {provider_name}",
                provider=provider_name,
            )
        deleted = self._config.delete_llm_provider(provider_name)
        if not deleted:
            return self._error(
                "delete_failed",
                f"Failed to delete LLM provider: {provider_name}",
                provider=provider_name,
            )
        if save:
            self._config.save()
        return {"ok": True, "provider": provider_name}

    def switch_provider(self, provider: str, *, save: bool = True) -> dict[str, Any]:
        """切换当前 provider；切换前校验配置完整性。"""
        provider_name = self._normalize_provider(provider)
        if not provider_name:
            return self._error("missing_provider", "LLM provider name is required")
        logger.info(
            "LLM manager switch_provider: stage=config provider=%s path=%s",
            provider_name,
            self._config.config_path,
        )
        provider_config = self._config.get_llm_provider_config(provider_name)
        if not self._provider_exists(provider_name):
            return self._error(
                "provider_not_found",
                f"LLM provider not found: {provider_name}",
                provider=provider_name,
            )

        validation_error = self.validate_provider(provider_name, provider_config)
        if validation_error is not None:
            return validation_error

        self._config.set_llm_current_provider(provider_name)
        self._config.set_llm_last_provider(provider_name)
        if save:
            self._config.save()
        return {"ok": True, "provider": self.get_provider(provider_name, redacted=True)}

    def get_current_provider(self, *, redacted: bool = True) -> dict[str, Any]:
        """获取当前 provider 配置；默认脱敏。"""
        provider_name = self._config.get_llm_runtime_provider_name()
        return self.get_provider(provider_name, redacted=redacted)

    def get_provider(self, provider: str, *, redacted: bool = True) -> dict[str, Any]:
        """获取指定 provider 配置。"""
        provider_name = self._normalize_provider(provider)
        if not provider_name:
            return {}
        return self._config.get_llm_provider_config(provider_name, redacted=redacted)

    def save_exit_state(
        self, provider: str | None = None, *, save: bool = True
    ) -> dict[str, Any]:
        """保存退出时使用的 provider。"""
        provider_name = self._normalize_provider(
            provider or self._config.get_llm_current_provider_name()
        )
        if not provider_name:
            return self._error("missing_provider", "No current LLM provider to save")
        if not self._provider_exists(provider_name):
            return self._error(
                "provider_not_found",
                f"LLM provider not found: {provider_name}",
                provider=provider_name,
            )
        self._config.set_llm_last_provider(provider_name)
        if save:
            self._config.save()
        return {"ok": True, "provider": provider_name}

    def restore_startup_provider(self, *, save: bool = True) -> dict[str, Any]:
        """启动时优先恢复 last_provider，否则保留安装阶段写入的默认 provider。"""
        last_provider = self._normalize_provider(
            self._config.get_llm_last_provider_name()
        )
        current_provider = self._normalize_provider(
            self._config.get_llm_current_provider_name()
        )
        provider_name = (
            last_provider
            if last_provider and self._provider_exists(last_provider)
            else current_provider
        )
        if not provider_name:
            return self._error(
                "missing_provider", f"No LLM provider configured. {self.SETUP_HINT}"
            )
        if not self._provider_exists(provider_name):
            return self._error(
                "provider_not_found",
                f"LLM provider not found: {provider_name}. {self.SETUP_HINT}",
                provider=provider_name,
            )

        restored_last_provider = bool(
            last_provider
            and provider_name == last_provider
            and current_provider != provider_name
        )
        if current_provider != provider_name:
            self._config.set_llm_current_provider(provider_name)
        if current_provider != provider_name and (save or restored_last_provider):
            self._config.save()
        return {"ok": True, "provider": self.get_provider(provider_name, redacted=True)}

    def validate_provider(
        self, provider: str, values: dict[str, Any] | None = None
    ) -> dict[str, Any] | None:
        """校验服务地址和模型，兼容本机免密端点。"""
        provider_name = self._normalize_provider(provider)
        raw_values = dict(values or self._config.get_llm_provider_config(provider_name))
        config = LLMProviderConfig.from_mapping(provider_name, raw_values)
        if config.option_error:
            return self._error("invalid_provider_options", config.option_error, provider=provider_name)
        if config.base_url:
            try:
                validate_base_url(config.base_url, config.api_format)
            except ValueError as exc:
                return self._error("invalid_base_url", str(exc), provider=provider_name)
        missing = config.missing_fields()
        if not missing:
            return None
        code_by_field = {
            "base_url": "missing_base_url",
            "api_key": "missing_api_key",
            "model": "missing_model",
        }
        error_code = code_by_field.get(missing[0], "incomplete_provider_config")
        return self._error(
            error_code,
            "LLM provider configuration is incomplete in "
            + str(self._config.config_path)
            + ": provider="
            + provider_name
            + " missing "
            + ", ".join(missing)
            + ". Check provider/model/base_url/api_key. "
            + self.SETUP_HINT,
            provider=provider_name,
            details={
                "missing": missing,
                "config_path": str(self._config.config_path),
                "config": config.safe_dict(),
            },
        )

    def create_client(self, provider: str | None = None) -> LLMClient | dict[str, Any]:
        """基于当前/恢复 provider 创建 LLMClient；配置异常时返回结构化错误。"""
        if provider is None:
            logger.debug(
                "LLM manager create_client: stage=restore path=%s",
                self._config.config_path,
            )
            restore_result = self.restore_startup_provider(save=False)
            if not restore_result["ok"]:
                return restore_result
        provider_name = self._normalize_provider(
            provider or self._config.get_llm_runtime_provider_name()
        )
        if not provider_name:
            return self._error(
                "missing_provider", f"No LLM provider configured. {self.SETUP_HINT}"
            )
        if not self._provider_exists(provider_name):
            return self._error(
                "provider_not_found",
                f"LLM provider not found: {provider_name}. {self.SETUP_HINT}",
                provider=provider_name,
            )
        provider_config = self._config.get_llm_provider_config(provider_name)
        validation_error = self.validate_provider(provider_name, provider_config)
        if validation_error is not None:
            return validation_error
        try:
            logger.debug(
                "LLM manager create_client: stage=create provider=%s path=%s",
                provider_name,
                self._config.config_path,
            )
            client = create_llm_client(provider_name, config=provider_config)
        except Exception as exc:
            return self._error(
                "client_creation_failed",
                f"Failed to create LLM client for provider {provider_name}: {exc}",
                provider=provider_name,
            )
        tracker = TokenTracker(self._config.config_path.parent / "tokens.jsonl")
        return TrackedLLMClient(client, provider_name, tracker)

    def _provider_exists(self, provider: str) -> bool:
        return provider in self._config.get_llm_providers()

    @staticmethod
    def _normalize_provider(provider: str | None) -> str:
        return str(provider or "").strip().lower()

    @staticmethod
    def _default_api_format(provider: str) -> str:
        from core.llm_providers.config import _infer_api_format

        return _infer_api_format(provider)

    @staticmethod
    def _error(
        code: str,
        message: str,
        *,
        provider: str = "",
        details: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        error: dict[str, Any] = {
            "code": code,
            "message": redact_sensitive(message),
        }
        if provider:
            error["provider"] = provider
        if details:
            error["details"] = redact_sensitive(details)
        return {"ok": False, "error": error}
