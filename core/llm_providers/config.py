"""Unified LLM provider configuration helpers."""

from __future__ import annotations

import math
import os
import re
from dataclasses import dataclass, field
from ipaddress import ip_address
from typing import Any, Mapping
from urllib.parse import unquote, urlsplit

from permission.redaction import is_sensitive_key, redact_sensitive


def is_credential_header(name: str) -> bool:
    """Cover custom proxy credentials as well as standard authentication headers."""
    return (
        is_sensitive_key(name, allow_env_names=False)
        or "key" in name.lower()
        or "auth" in re.split(r"[-_.]", name.lower())
    )


def _endpoint(value: str) -> tuple[str, bool]:
    """Classify explicit loopback endpoints without resolving arbitrary hostnames."""
    invalid = "LLM provider base_url is invalid"
    if (not isinstance(value, str) or len(value) > 2048 or not value.isascii()
            or any(ord(ch) <= 32 or ord(ch) == 127 or ch in "\\?#" for ch in value)):
        raise ValueError(invalid)
    try:
        parts = urlsplit(value)
        port = parts.port
    except ValueError:
        raise ValueError(invalid) from None
    if parts.username is not None or parts.password is not None:
        raise ValueError("LLM provider base_url must not include credentials")
    host = parts.hostname
    if not host or "%" in host or port == 0 or parts.scheme not in ("http", "https"):
        raise ValueError(invalid)
    # urlsplit tolerates trailing junk after an IPv6 literal and empty ports.
    authority = f"[{host}]" if ":" in host else host
    if port is not None:
        authority += f":{port}"
    if parts.netloc.lower() != authority:
        raise ValueError(invalid)
    try:
        address = ip_address(host)
        local = address.is_loopback if address.version == 4 else address.compressed == "::1"
    except ValueError:
        if (len(host) > 253 or re.fullmatch(r"[0-9.]+", host)
                or not all(re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
                           for label in host.split("."))):
            raise ValueError(invalid) from None
        local = host == "localhost"
    if parts.scheme == "http" and not local:
        raise ValueError("Remote LLM providers require HTTPS")
    path = parts.path
    if "//" in path or re.search(r"%2[eE]|%(?![0-9a-fA-F]{2})", path):
        raise ValueError(invalid)
    for segment in path.split("/"):
        decoded = unquote(segment, errors="strict")
        if (
            decoded in (".", "..")
            or not decoded.isprintable()
            or redact_sensitive(decoded) != decoded
            or any(ch in "\\/?#%" for ch in decoded)
        ):
            raise ValueError(invalid)
    if host == "localhost":
        # Match the native client and avoid DNS or hosts-file overrides.
        parts = parts._replace(netloc="127.0.0.1" + (f":{port}" if port else ""))
    return parts.geturl().rstrip("/"), local


def validate_base_url(base_url: str, api_format: str | None = None) -> str:
    """Validate an endpoint and optionally peel a matching API route from it."""
    base, _ = _endpoint(base_url)
    if api_format is None:
        return base
    paths = {"anthropic": "/messages", "responses": "/responses", "openai_responses": "/responses"}
    expected = paths.get(api_format, "/chat/completions")
    routes = ("/chat/completions", "/responses", "/messages")
    prefix = urlsplit(base).path
    for path in routes:
        if prefix.endswith(path):
            if path != expected or prefix.removesuffix(path).endswith(routes):
                raise ValueError("LLM provider URL does not match api_format")
            return base.removesuffix(path)
    return base


def is_local_endpoint(base_url: str) -> bool:
    try:
        return _endpoint(base_url)[1]
    except ValueError:
        return False


def safe_base_url(base_url: str) -> str:
    """Never include malformed credentials or query strings in diagnostics."""
    try:
        return str(redact_sensitive(validate_base_url(base_url)))
    except ValueError:
        return "<invalid>" if base_url else ""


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
        if is_credential_header(key):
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
    explicit_key_env: bool = False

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
        base_url = "" if raw_base_url is None else str(raw_base_url)
        raw_model = raw.get("model", None)
        if raw_model is None and normalized_provider == "openrouter":
            raw_model = _default_model(normalized_provider)
        model = "" if raw_model is None else str(raw_model).strip()

        api_key = raw.get("api_key")
        api_key_env = raw.get("api_key_env")
        if "api_key_env" not in raw and not is_local_endpoint(base_url):
            api_key_env = _default_api_key_env(normalized_provider)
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
            api_key=str(api_key or "").strip(),
            model=model,
            timeout=timeout,
            generation=options,
            option_error=option_error,
            explicit_key_env=bool(raw.get("api_key_env")),
            headers={str(key): str(value) for key, value in headers.items()},
        )

    def missing_fields(self) -> list[str]:
        """Return required fields missing after env resolution and normalization."""
        return [
            field
            for field in self.REQUIRED_FIELDS
            if not str(getattr(self, field, "") or "").strip()
            and not (field == "api_key" and not self.explicit_key_env and is_local_endpoint(self.base_url))
        ]

    def validation_error(self) -> dict[str, Any] | None:
        """Return a structured validation error if required fields are missing."""
        if self.option_error:
            return self.error("invalid_provider_options", self.option_error)
        if not self.base_url:
            return self.error("missing_base_url", "LLM provider base_url is required")
        try:
            validate_base_url(self.base_url, self.api_format)
        except ValueError as exc:
            return self.error("invalid_base_url", str(exc))
        if not self.api_key and (self.explicit_key_env or not is_local_endpoint(self.base_url)):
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
            "base_url": safe_base_url(self.base_url),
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
