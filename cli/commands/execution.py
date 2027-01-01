"""CLI commands for LLM execution configuration."""

from __future__ import annotations

import json
import logging

from core.services import LLMService
from permission.redaction import redact_sensitive

logger = logging.getLogger(__name__)


def _log_provider_result(result: dict) -> None:
    """Keep public generation limits readable without exempting other token fields."""
    safe = redact_sensitive(result)

    def show_limit(provider: dict, target: dict) -> None:
        value = provider.get("max_tokens")
        if type(value) is int and value > 0:
            target["max_tokens"] = value

    if isinstance(result.get("providers"), dict):
        for name, provider in result["providers"].items():
            target = safe["providers"].get(name)
            if isinstance(provider, dict) and isinstance(target, dict):
                show_limit(provider, target)
    elif isinstance(result.get("provider"), dict):
        show_limit(result["provider"], safe["provider"])
    else:
        show_limit(result, safe)
    logger.info(json.dumps(safe, ensure_ascii=False, indent=2), extra={"data_output": True})


def llm_add(
    cli,
    provider: str,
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
    headers: dict | None = None,
    set_current: bool = False,
) -> dict:
    """Add or update an LLM provider through the shared manager."""
    values = LLMService.provider_values(
        api_format=api_format,
        base_url=base_url,
        api_key=api_key,
        api_key_env=api_key_env,
        model=model,
        timeout=timeout,
        temperature=temperature,
        max_tokens=max_tokens,
        top_p=top_p,
        headers=headers,
    )
    service = cli.service(LLMService)
    result = service.legacy_result(
        service.add_provider(provider, values, set_current=set_current)
    )
    _log_provider_result(result)
    return result


def llm_list(cli) -> dict:
    """List configured LLM providers with secret-safe output."""
    service = cli.service(LLMService)
    result = service.legacy_result(service.list_providers())
    _log_provider_result(result)
    return result


def llm_show(cli, provider: str | None = None) -> dict:
    """Show one LLM provider, defaulting to the current provider, redacted."""
    service = cli.service(LLMService, restore_on_startup=provider is None)
    result = service.legacy_result(service.show_provider(provider))
    _log_provider_result(result)
    return result


def llm_switch(cli, provider: str) -> dict:
    """Persistently switch the current LLM provider."""
    service = cli.service(LLMService)
    result = service.legacy_result(service.switch_provider(provider))
    _log_provider_result(result)
    return result
