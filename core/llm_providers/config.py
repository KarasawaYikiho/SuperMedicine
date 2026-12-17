"""Unified LLM provider configuration helpers."""

from __future__ import annotations

from dataclasses import dataclass, field
import math
import os
from typing import Any, Mapping

from permission.redaction import redact_sensitive


_SECRET_KEYS = ("api_key", "authorization", "x-api-key", "key", "token")


def provider_options(values: Mapping[str, Any], api_format: str) -> dict[str, int | float]:
    """Normalize limits before a provider is selected or contacted."""
    if api_format not in {"openai", "openai_responses", "responses", "anthropic", "openrouter"}:
        raise ValueError("Unsupported api_format")
    result: dict[str, int | float] = {}
    if "top_k" in values and api_format != "anthropic":
        raise ValueError("top_k requires anthropic format")
    if "max_output_tokens" in values:
        if api_format not in {"openai_responses", "responses"}:
            raise ValueError("max_output_tokens requires responses format")
        if "max_tokens" in values:
            raise ValueError("Specify only one output token limit")
        values = {**values, "max_tokens": values["max_output_tokens"]}
    for name in (
        "timeout", "temperature", "top_p", "max_tokens", "top_k",
        "frequency_penalty", "presence_penalty",
    ):
        if name not in values:
            continue
        try:
            raw = str(values[name])
            value = int(raw) if name in {"max_tokens", "top_k"} else float(raw)
            valid = math.isfinite(value)
        except (ValueError, OverflowError):
            raise ValueError(f"Invalid provider option: {name}") from None
        if name == "temperature":
            valid = valid and 0 <= value <= (1 if api_format == "anthropic" else 2)
        elif name == "top_p":
            valid = valid and 0 < value <= 1
        elif name in {"frequency_penalty", "presence_penalty"}:
            valid = valid and api_format in {"openai", "openrouter"} and -2 <= value <= 2
        else:
            valid = valid and value > 0
        if not valid:
            raise ValueError(f"Invalid provider option: {name}")
        result[name] = value
    return result


def redact_secret(value: Any) -> str:
    """Return a non-reversible placeholder for secret values."""
    if value is None or value == "":
        return ""
    return "<redacted>"


def sanitize_error_message(message: str, secrets: list[str] | tuple[str, ...]) -> str:
    """Remove known raw secret values from an error message."""
    sanitized = message
    for secret in secrets:
        if secret:
            sanitized = sanitized.replace(secret, "<redacted>")
    sanitized = redact_sensitive(sanitized)
    for secret in secrets:
        if secret:
            sanitized = sanitized.replace(secret, "<redacted>")
    return sanitized


def sanitized_headers(headers: Mapping[str, Any] | None) -> dict[str, Any]:
    """Return headers with secret-looking values redacted."""
    result: dict[str, Any] = {}
    for key, value in (headers or {}).items():
        lowered = key.lower()
        if any(secret_key in lowered for secret_key in _SECRET_KEYS):
            result[key] = redact_secret(value)
        else:
            result[key] = redact_sensitive(value)
    return result


@dataclass(frozen=True)
class LLMProviderConfig:
    """Provider-neutral configuration for OpenAI and Anthropic API formats."""

    provider: str
    api_format: str
    base_url: str
    api_key: str
    model: str
    timeout: float = 60.0
    headers: dict[str, str] = field(default_factory=dict)
    generation: dict[str, int | float] = field(default_factory=dict)
    option_error: str = ""

    REQUIRED_FIELDS = ("base_url", "api_key", "model")

    @classmethod
    def from_mapping(
        cls,
        provider: str,
        values: Mapping[str, Any] | None = None,
        **overrides: Any,
    ) -> "LLMProviderConfig":
        """Build a normalized config from file/env-injected values and kwargs."""
        raw = dict(values or {})
        raw.update(
            {key: value for key, value in overrides.items() if value is not None}
        )

        normalized_provider = str(raw.get("provider") or provider).strip().lower()
        api_format = str(
            raw.get("api_format")
            or raw.get("format")
            or _default_api_format(normalized_provider)
        ).lower()
        raw_base_url = raw.get("base_url", raw.get("baseURL", None))
        if raw_base_url is None and normalized_provider == "openrouter":
            raw_base_url = _default_base_url(normalized_provider)
        base_url = "" if raw_base_url is None else str(raw_base_url).strip()
        raw_model = raw.get("model", None)
        if raw_model is None and normalized_provider == "openrouter":
            raw_model = _default_model(normalized_provider)
        model = "" if raw_model is None else str(raw_model).strip()

        api_key = raw.get("api_key")
        api_key_env = raw.get("api_key_env") or _default_api_key_env(
            normalized_provider
        )
        if not api_key and api_key_env:
            api_key = os.environ.get(str(api_key_env), "")

        option_error = ""
        try:
            options = provider_options(raw, api_format)
        except ValueError as exc:
            options = {}
            option_error = str(exc)
        timeout = float(options.pop("timeout", 60.0))

        headers = raw.get("headers") or {}
        if not isinstance(headers, Mapping):
            headers = {}

        return cls(
            provider=normalized_provider,
            api_format=api_format,
            base_url=base_url,
            api_key=str(api_key or ""),
            model=model,
            timeout=timeout,
            generation=options,
            option_error=option_error,
            headers={str(key): str(value) for key, value in headers.items()},
        )

    def missing_fields(self) -> list[str]:
        """Return required fields missing after env resolution and normalization."""
        return [
            field
            for field in self.REQUIRED_FIELDS
            if not str(getattr(self, field, "") or "").strip()
        ]

    def validation_error(self) -> dict[str, Any] | None:
        """Return a structured validation error if required fields are missing."""
        if self.option_error:
            return self.error("invalid_provider_options", self.option_error)
        if not self.base_url:
            return self.error("missing_base_url", "LLM provider base_url is required")
        if not self.api_key:
            return self.error("missing_api_key", "LLM provider api_key is required")
        if not self.model:
            return self.error("missing_model", "LLM provider model is required")
        return None

    def error(self, code: str, message: str) -> dict[str, Any]:
        """Build a structured, secret-safe error response."""
        return {
            "content": "",
            "model": self.model,
            "usage": {},
            "error": {
                "code": code,
                "message": sanitize_error_message(message, [self.api_key]),
                "provider": self.provider,
            },
        }

    def safe_dict(self) -> dict[str, Any]:
        """Return config suitable for logs/docs/tests without exposing secrets."""
        return {
            "provider": self.provider,
            "api_format": self.api_format,
            "base_url": self.base_url,
            "api_key": redact_secret(self.api_key),
            "model": self.model,
            "timeout": self.timeout,
            **self.generation,
            "headers": sanitized_headers(self.headers),
        }


_PROVIDER_FORMAT_HINTS: dict[str, str] = {
    "anthropic": "anthropic",
    "claude": "anthropic",
}


def _infer_api_format(provider: str) -> str:
    normalized = provider.strip().lower()
    for hint, fmt in _PROVIDER_FORMAT_HINTS.items():
        if hint in normalized:
            return fmt
    return "openai"


def _default_api_format(provider: str) -> str:
    return _infer_api_format(provider)


def _default_base_url(provider: str) -> str:
    defaults = {
        "openrouter": "https://openrouter.ai/api/v1",
    }
    return defaults.get(provider, "")


def _default_model(provider: str) -> str:
    defaults = {
        "openrouter": "anthropic/claude-3.5-sonnet",
    }
    return defaults.get(provider, "")


_PROVIDER_ENV_MAP: dict[str, str] = {
    "openai": "OPENAI_API_KEY",
    "anthropic": "ANTHROPIC_API_KEY",
    "openrouter": "OPENROUTER_API_KEY",
}


def _default_api_key_env(provider: str) -> str:
    return _PROVIDER_ENV_MAP.get(provider, f"{provider.upper()}_API_KEY")
