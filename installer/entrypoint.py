#!/usr/bin/env python3
"""SuperMedicine standalone/unified installer.

The default ``--init`` path is intentionally core-only: it creates the
``.supermedicine`` project configuration and canonical permission policy
without inspecting OpenCode, Claude Code, or any other assistant-platform
runtime/config directories. Platform discovery remains available only through
the explicit optional ``--detect`` command.
"""

from __future__ import annotations

import argparse
import json
import getpass
import importlib.util
import logging
import os
from collections.abc import Callable, Iterator
from contextlib import contextmanager, suppress
import sys
import tempfile
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, cast

import yaml

from core import PUBLIC_VERSION
from core.logs.formatting import configure_console
from core.llm_providers.config import (
    LLMProviderConfig,
    _PROVIDER_ENV_MAP,
    _infer_api_format,
    is_local_endpoint,
    validate_base_url,
)
from permission.redaction import redact_sensitive
from core.secure_files import secure_config_permissions
from permission.policy import DEFAULT_POLICY_RELATIVE_PATH, ensure_default_policy
from installer.component_installer import (
    ComponentError,
    InstallService,
    checked_target,
    copy_install_files,
    get_component_files,
    manifest_for_root,
)

logger = logging.getLogger("Install")

INSTALLER_TITLE = "SuperMedicine 安装向导"
INSTALLER_RULE = "=" * 52


def _configure_stdio_errors() -> None:
    """Keep argparse/help output writable on narrow Windows stdio encodings."""

    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure is None:
            continue
        try:
            reconfigure(errors="backslashreplace")
        except (AttributeError, TypeError, ValueError):
            continue


DEFAULT_CONFIG: dict[str, Any] = {
    "project_name": "supermedicine",
    "version": PUBLIC_VERSION,
    "llm": {
        "provider": "",
        "providers": {},
    },
}

INSTALL_RECORD_RELATIVE = Path(".supermedicine") / "install-record.json"
CONFIG_RELATIVE = Path(".supermedicine") / "config.yaml"
INSTALL_RECORD_SCHEMA_VERSION = 1
INSTALL_RECORD_NAME = "supermedicine"
PAYLOAD_COLLISION_PATHS: tuple[Path, ...] = (
    Path("cli_entry.py"),
    Path("install_entry.py"),
    Path("installer") / "entrypoint.py",
    Path("installer") / "exe_release.py",
    Path("core"),
    Path("permission"),
    Path("dist") / "SuperMedicine.exe",
    Path("SuperMedicine.exe"),
)


@dataclass(frozen=True)
class ExistingInstallEvidence:
    kind: str
    path: Path
    priority: int
    detail: str = ""


@dataclass(frozen=True)
class ExistingInstallDetection:
    installed: bool
    project_dir: Path
    primary: ExistingInstallEvidence | None = None
    evidence: tuple[ExistingInstallEvidence, ...] = field(default_factory=tuple)

    @property
    def reason(self) -> str:
        return self.primary.kind if self.primary is not None else "none"


PROVIDER_ENV_NAMES = dict(_PROVIDER_ENV_MAP)

INSTALL_ENV_NAMES = {
    "provider": "SM_LLM_PROVIDER",
    "base_url": "SM_LLM_BASE_URL",
    "api_key": "SM_LLM_API_KEY",
    "model": "SM_LLM_MODEL",
}

_PROVIDER_DEFAULTS: dict[str, dict[str, str]] = {
    "openai": {
        "base_url": "https://api.openai.com/v1",
        "model": "gpt-4o-mini",
    },
    "anthropic": {
        "base_url": "https://api.anthropic.com/v1",
        "model": "claude-3-5-sonnet-latest",
    },
    "openrouter": {
        "base_url": "https://openrouter.ai/api/v1",
        "model": "anthropic/claude-3.5-sonnet",
    },
}


def _default_config_text() -> str:
    header = (
        "# SuperMedicine 配置\n"
        "# LLM provider template. 支持任意 provider 名称。\n"
        "# api_format 决定 HTTP 请求格式: openai (兼容 DeepSeek/智谱/Ollama 等) 或 anthropic\n"
        "# 根据 provider 名称自动推断 api_format，也可手动指定。\n"
    )
    return header + yaml.safe_dump(DEFAULT_CONFIG, sort_keys=False, allow_unicode=True)


def _deep_merge_missing(
    target: dict[str, Any], defaults: dict[str, Any]
) -> dict[str, Any]:
    for key, value in defaults.items():
        if key not in target:
            target[key] = value
        elif isinstance(target[key], dict) and isinstance(value, dict):
            _deep_merge_missing(target[key], value)
    return target


def _load_config(config_file: Path) -> dict[str, Any]:
    if not config_file.exists():
        return cast(dict[str, Any], yaml.safe_load(_default_config_text()) or {})
    loaded = yaml.safe_load(config_file.read_text(encoding="utf-8"))
    if not isinstance(loaded, dict):
        raise ValueError("现有 config.yaml 格式无效，拒绝覆盖。")
    defaults = cast(dict[str, Any], yaml.safe_load(_default_config_text()) or {})
    return _deep_merge_missing(loaded, defaults)


def _write_config(config_file: Path, config: dict[str, Any]) -> None:
    header = (
        "# SuperMedicine 配置\n"
        "# Local project configuration. Keep API keys private and do not commit\n"
        "# real secrets from a user workspace.\n"
    )
    text = header + yaml.safe_dump(config, sort_keys=False, allow_unicode=True)
    _atomic_write(config_file, text.encode("utf-8"))
    secure_config_permissions(config_file)


def _normalize_provider(provider: str | None) -> str | None:
    if provider is None or not provider.strip():
        return None
    normalized = provider.strip().lower()
    return normalized


def _optional_string(value: Any) -> str | None:
    if value is None:
        return None
    return str(value)


def _provider_api_format(provider: str) -> str:
    return _infer_api_format(provider)


def _provider_api_key_env(provider: str) -> str:
    return PROVIDER_ENV_NAMES.get(provider, f"{provider.upper()}_API_KEY")


def _require_complete_llm_config(
    *,
    provider: str | None,
    base_url: str | None,
    api_key: str | None,
    model: str | None,
) -> str:
    normalized_provider = _normalize_provider(provider)
    missing: list[str] = []
    if normalized_provider is None:
        missing.append("provider")
    if not base_url or not base_url.strip():
        missing.append("base_url")
    if (not api_key or not api_key.strip()) and not is_local_endpoint(base_url or ""):
        missing.append("api_key")
    if not model or not model.strip():
        missing.append("model")
    if missing:
        raise ValueError(
            "初始化需要完整 LLM Provider 配置；缺失: "
            + ", ".join(missing)
            + "。请使用 --interactive，或提供 --provider/--base-url/--api-key/--model、--llm-config、SM_LLM_* 环境变量。"
            " 配置优先级: CLI 参数 > 环境变量 > --llm-config。待补充字段: "
            + ", ".join(missing)
        )
    _validate_install_llm_config(
        provider=normalized_provider or "",
        base_url=base_url or "",
        api_key=api_key or "",
        model=model or "",
    )
    return normalized_provider or ""


def _validate_install_llm_config(
    *, provider: str, base_url: str, api_key: str, model: str
) -> None:
    config = LLMProviderConfig.from_mapping(
        provider,
        {
            "provider": provider,
            "base_url": base_url,
            "api_key": api_key,
            "model": model,
        },
    )
    missing = config.missing_fields()
    if missing:
        raise ValueError("LLM Provider 配置不完整，缺少: " + ", ".join(missing))
    validate_base_url(config.base_url, config.api_format)


def _redact(value: str | None) -> str:
    return "<redacted>" if value else ""


def _utc_now_iso() -> str:
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat()


def _safe_relative_string(path: Path, root: Path) -> str:
    try:
        return (
            path.resolve(strict=False)
            .relative_to(root.resolve(strict=False))
            .as_posix()
        )
    except ValueError:
        return str(path)


def _read_package_version() -> str:
    return str(DEFAULT_CONFIG.get("version", ""))


def _atomic_write(path: Path, payload: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    handle = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
    temporary = Path(handle.name)
    try:
        with handle:
            handle.write(payload)
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def _atomic_write_json(path: Path, data: dict[str, Any]) -> None:
    text = json.dumps(data, ensure_ascii=False, indent=2, sort_keys=True) + "\n"
    _atomic_write(path, text.encode("utf-8"))


def detect_existing_install(
    project_dir: Path,
    *,
    desktop_dir: Path | None = None,
    exe_target_name: str | None = None,
    include_project: bool = True,
    include_payload: bool = True,
) -> ExistingInstallDetection:
    """Detect an existing SuperMedicine install without modifying files.

    Priority is deterministic: install record, config file, payload collision,
    then desktop executable collision.
    """

    project_dir = Path(project_dir).expanduser().resolve()
    evidence: list[ExistingInstallEvidence] = []
    record_path = project_dir / INSTALL_RECORD_RELATIVE
    config_path = project_dir / CONFIG_RELATIVE
    if include_project and record_path.is_file():
        evidence.append(
            ExistingInstallEvidence("install-record", record_path, 10, "record exists")
        )
    if include_project and config_path.is_file():
        evidence.append(
            ExistingInstallEvidence("config", config_path, 20, "config exists")
        )
    if include_project and include_payload:
        for relative in PAYLOAD_COLLISION_PATHS:
            candidate = project_dir / relative
            if candidate.exists():
                evidence.append(
                    ExistingInstallEvidence(
                        "payload-collision", candidate, 30, relative.as_posix()
                    )
                )
                break
    if desktop_dir is not None:
        desktop_candidate = Path(desktop_dir).expanduser() / (
            exe_target_name or "SuperMedicine.exe"
        )
        if desktop_candidate.exists():
            evidence.append(
                ExistingInstallEvidence(
                    "desktop-exe-collision", desktop_candidate, 40, "desktop exe exists"
                )
            )
    ordered = tuple(sorted(evidence, key=lambda item: item.priority))
    return ExistingInstallDetection(
        bool(ordered), project_dir, ordered[0] if ordered else None, ordered
    )


def _record_artifact_value(value: Any, project_dir: Path) -> str | None:
    if value is None:
        return None
    path = Path(value)
    if not path.is_absolute():
        return path.as_posix()
    return _safe_relative_string(path, project_dir)


def _read_install_record(root: Path) -> dict[str, Any]:
    path = checked_target(root, INSTALL_RECORD_RELATIVE)
    if not path.exists():
        return {}
    try:
        record = json.loads(path.read_text(encoding="utf-8"))
    except (UnicodeError, json.JSONDecodeError) as exc:
        raise ComponentError("安装记录已损坏，未覆盖现有文件。") from exc
    if (not isinstance(record, dict) or record.get("name") != INSTALL_RECORD_NAME
            or record.get("install_dir", str(root)) != str(root)):
        raise ComponentError("安装记录无效，未覆盖现有文件。")
    return record


def _owned_files(record: dict[str, Any], root: Path) -> set[str]:
    artifacts = record.get("artifacts")
    legacy = artifacts.get("payload_files", []) if (
        isinstance(artifacts, dict) and record.get("install_dir") == str(root)
    ) else []
    files = record.get("payload_files", legacy)
    if not isinstance(files, list) or any(not isinstance(name, str) for name in files):
        raise ComponentError("安装文件清单无效，未覆盖现有文件。")
    return set(files)


def write_install_record(
    project_dir: Path,
    *,
    artifacts: dict[str, Any] | None = None,
    mode: str = "init",
) -> dict[str, Any]:
    """Write or refresh secret-free installer ownership metadata."""

    project_dir = Path(project_dir).expanduser().resolve()
    record_path = checked_target(project_dir, INSTALL_RECORD_RELATIVE)
    previous = _read_install_record(project_dir)
    now = _utc_now_iso()
    record: dict[str, Any] = {
        "schema_version": INSTALL_RECORD_SCHEMA_VERSION,
        "name": INSTALL_RECORD_NAME,
        "version": str(DEFAULT_CONFIG.get("version", "")),
        "package_version": _read_package_version(),
        "install_dir": str(project_dir),
        "created_at": previous.get("created_at") or now,
        "updated_at": now,
        "mode": mode,
        "artifacts": previous.get("artifacts", {}),
    }
    # A later desktop-only copy must not detach the existing payload from
    # the uninstaller. Carry forward only previously recorded ownership.
    previous_artifacts = previous.get("artifacts")
    for key in ("payload_files", "installed_components", "binaries", "user_data_paths"):
        prior_values = previous.get(key)
        # Migrate a legacy inventory only for this exact installation. An
        # explicit empty list means ownership was retired, not missing.
        if (
            key not in previous and isinstance(previous_artifacts, dict)
            and previous.get("name") == INSTALL_RECORD_NAME
            and previous.get("install_dir") == str(project_dir)
        ):
            prior_values = previous_artifacts.get(key)
        if isinstance(prior_values, list):
            record[key] = prior_values
    if artifacts:
        merged = dict(
            record["artifacts"] if isinstance(record["artifacts"], dict) else {}
        )
        for key, value in artifacts.items():
            if value is None:
                continue
            if isinstance(value, list):
                normalized_values = [
                    item
                    for item in (_record_artifact_value(v, project_dir) for v in value)
                    if item
                ]
                if key in ("payload_files", "installed_components", "binaries", "user_data_paths"):
                    prior = record.get(key, [])
                    normalized_values = list(dict.fromkeys([
                        *(item for item in prior if isinstance(item, str)),
                        *normalized_values,
                    ]))
                merged[key] = normalized_values
                record[key] = normalized_values
            else:
                normalized_value = _record_artifact_value(value, project_dir)
                merged[key] = normalized_value
                record[key] = normalized_value
        record["artifacts"] = merged
    _atomic_write_json(record_path, record)
    return record


def _resolve_install_value(name: str, explicit: str | None) -> str | None:
    if explicit:
        return explicit
    return os.environ.get(INSTALL_ENV_NAMES[name])


def _resolve_api_key(
    provider: str | None, explicit: str | None, *, base_url: str | None = None,
) -> str | None:
    if explicit or is_local_endpoint(base_url or ""):
        return explicit
    generic = os.environ.get(INSTALL_ENV_NAMES["api_key"])
    if generic:
        return generic
    if provider:
        return os.environ.get(_provider_api_key_env(provider))
    return None


def _prompt_value(
    prompt: str, default: str | None = None, *, secret: bool = False
) -> str | None:
    suffix = f" [{default}]" if default and not secret else ""
    if secret:
        if sys.stdin.isatty():
            value = getpass.getpass(f"{prompt}: ").strip()
        else:
            value = input(f"{prompt}: ").strip()
    else:
        value = input(f"{prompt}{suffix}: ").strip()
    if value:
        return value
    return default


def _prompt_required_value(
    prompt: str, default: str | None = None, *, secret: bool = False
) -> str:
    while True:
        value = _prompt_value(prompt, default, secret=secret)
        if value and value.strip():
            return value.strip()
        logger.info("提示: %s 不能为空。", prompt)


def _prompt_base_url(default: str | None = None) -> str:
    while True:
        value = _prompt_required_value("Base URL", default)
        try:
            return validate_base_url(value)
        except ValueError:
            logger.info("请使用 HTTPS 或本机回环地址，例如 http://127.0.0.1:11434/v1。")


def _prompt_path(prompt: str, default: Path) -> Path:
    value = _prompt_value(prompt, str(default))
    return Path(value or str(default)).expanduser().resolve()


def _provider_defaults(provider: str | None) -> dict[str, str]:
    if provider is None:
        return {}
    return _PROVIDER_DEFAULTS.get(provider, {})


def _collect_interactive_llm_config(
    *,
    provider: str | None = None,
    base_url: str | None = None,
    api_key: str | None = None,
    model: str | None = None,
) -> dict[str, str | None]:
    normalized_provider = _normalize_provider(
        _prompt_required_value("Provider", _normalize_provider(provider) or "openai")
    )
    if normalized_provider is None:
        raise ValueError("provider is required")
    defaults = _provider_defaults(normalized_provider)
    previous_url = base_url or defaults.get("base_url")
    base_url = _prompt_base_url(previous_url)
    if previous_url != base_url:
        api_key = None
    model = _prompt_required_value("Model", model or defaults.get("model"))
    if is_local_endpoint(base_url):
        api_key = _prompt_value("API key（本机可留空）", api_key, secret=True)
    else:
        api_key = _prompt_required_value("API key", api_key, secret=True)
    return {
        "provider": normalized_provider,
        "base_url": base_url,
        "api_key": api_key,
        "model": model,
    }


def install_selected_payload(
    service: InstallService,
    selected: list[str],
    destination: str | Path,
) -> dict[str, Any]:
    """One source/GUI install path. Only refresh files we previously copied."""
    root = Path(destination).expanduser().resolve()
    previous = _read_install_record(root)
    artifacts = previous.get("artifacts", {})
    owned = _owned_files(previous, root)
    if (
        not owned
        and "payload_files" not in previous
        and not (isinstance(artifacts, dict) and "payload_files" in artifacts)
        and previous.get("installed_components") == ["cli"]
        and previous.get("install_dir") == str(root)
        and "cli" in selected
    ):
        # Older installers recorded only the cli component, not individual
        # files. Migrate matching CLI paths, never the rest of the directory.
        owned = {
            rel.as_posix()
            for _, rel in get_component_files(service.components, ["cli"], service.source_root)
            if rel.parts[0] == "cli" and (root / rel).is_file()
        }
    update = bool(previous) or (root / CONFIG_RELATIVE).is_file()

    def record_copy(payload: dict[str, Any]) -> None:
        metadata = _install_record_artifacts_from_results(
            payload_result=payload, selected_components=selected
        )
        write_install_record(root, artifacts=metadata, mode="update" if update else "init")

    if update:
        logger.info("更新模式: 将保留 .supermedicine/config.yaml 和用户数据。")
    result = service.install(selected, root, overwrite=update, owned=owned, on_copied=record_copy)
    if result["status"] == "in-place":
        logger.info("已位于程序目录，不复制或登记现有源文件。")
        return result
    if result["status"] != "copied":
        raise ComponentError(f"安装未完成: {result.get('reason', 'no payload')}")
    return result


def _run_interactive_installer() -> None:
    logger.info("%s", INSTALLER_RULE)
    logger.info("%s", INSTALLER_TITLE)
    logger.info("%s", INSTALLER_RULE)
    logger.info("选择安装目录后自动安装；LLM 可在 GUI 或 TUI 中配置。")
    source_root = _release_entrypoint_dir()
    try:
        service = InstallService.from_manifest(
            manifest_for_root(source_root), source_root=source_root
        )
    except (OSError, KeyError, ValueError) as exc:
        raise ComponentError("缺少有效的 install.json，请使用完整的安装包。") from exc
    install_path = _prompt_path("安装目录", Path.cwd())
    result = install_selected_payload(service, service.default_selection(), install_path)
    logger.info("程序目录: %s（复制 %d 个文件）", install_path, result["file_count"])
    if (install_path / "cli_entry.py").is_file():
        logger.info("请在该目录运行 python cli_entry.py status 检查状态。")
        logger.info("OpenTUI 需 Bun 和 npm ci；源码桌面版需安装 .[desktop]。")


def _apply_llm_config(
    config: dict[str, Any],
    *,
    provider: str,
    base_url: str | None = None,
    api_key: str | None = None,
    model: str | None = None,
) -> None:
    llm = config.setdefault("llm", {})
    if not isinstance(llm, dict):
        llm = {}
        config["llm"] = llm
    providers = llm.setdefault("providers", {})
    if not isinstance(providers, dict):
        providers = {}
        llm["providers"] = providers
    provider_config = providers.setdefault(provider, {})
    if not isinstance(provider_config, dict) or (
        base_url and provider_config.get("base_url") and provider_config["base_url"] != base_url
    ):
        provider_config = {}
        providers[provider] = provider_config

    provider_config.setdefault("api_format", _provider_api_format(provider))
    if not is_local_endpoint(base_url or ""):
        provider_config.setdefault("api_key_env", _provider_api_key_env(provider))
    else:
        provider_config.pop("api_key_env", None)
        provider_config.pop("api_key", None)
    if base_url:
        provider_config["base_url"] = validate_base_url(base_url, provider_config["api_format"])
    if model:
        provider_config["model"] = model
    if api_key:
        provider_config["api_key"] = api_key
    llm["provider"] = provider
    llm.pop("last_provider", None)


def _load_llm_config_file(config_path: Path) -> dict[str, str | None]:
    if not config_path.exists():
        raise ValueError(f"LLM 配置文件不存在: {config_path}")
    loaded = yaml.safe_load(config_path.read_text(encoding="utf-8")) or {}
    if not isinstance(loaded, dict):
        raise ValueError("LLM 配置文件必须是 YAML mapping")

    llm = loaded.get("llm") if isinstance(loaded.get("llm"), dict) else loaded
    if not isinstance(llm, dict):
        raise ValueError("LLM 配置文件缺少 llm 配置段")

    provider = _normalize_provider(
        _optional_string(llm.get("provider") or loaded.get("provider"))
    )
    provider_config: dict[str, Any] = {}
    providers = llm.get("providers")
    if provider and isinstance(providers, dict):
        raw_provider_config = providers.get(provider, {})
        if isinstance(raw_provider_config, dict):
            provider_config = dict(raw_provider_config)
    elif provider is None and isinstance(providers, dict) and len(providers) == 1:
        provider, raw_provider_config = next(iter(providers.items()))
        provider = _normalize_provider(str(provider))
        if isinstance(raw_provider_config, dict):
            provider_config = dict(raw_provider_config)

    merged = dict(llm)
    merged.update(provider_config)
    return {
        "provider": provider,
        "base_url": _optional_string(merged.get("base_url") or merged.get("baseURL")),
        "api_key": _optional_string(merged.get("api_key")),
        "model": _optional_string(merged.get("model")),
    }


def write_llm_config(
    project_dir: Path,
    *,
    provider: str | None = None,
    base_url: str | None = None,
    api_key: str | None = None,
    model: str | None = None,
) -> None:
    logger.info(
        "Install stage=llm-config-write project_dir=%s provider=%s",
        project_dir,
        provider or "",
    )
    normalized_provider = _require_complete_llm_config(
        provider=provider,
        base_url=base_url,
        api_key=api_key,
        model=model,
    )
    config_file = checked_target(project_dir, CONFIG_RELATIVE)
    config_file.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    config = _load_config(config_file)
    _apply_llm_config(
        config,
        provider=normalized_provider,
        base_url=base_url,
        api_key=api_key,
        model=model,
    )
    _write_config(config_file, config)
    logger.info(
        "LLM 配置已写入: provider=%s model=%s api_key=%s",
        normalized_provider,
        model or config["llm"]["providers"][normalized_provider].get("model", ""),
        _redact(api_key),
    )


def detect_platform() -> str:
    """Optionally detect installed assistant-platform add-ons.

    This function is not called by ``init_config`` or by module import. Keeping
    it behind the explicit CLI flag preserves standalone initialization on
    hosts with no OpenCode/Claude Code assumptions.
    """
    if Path.home().joinpath(".claude").exists():
        return "claude-code"
    if Path.home().joinpath(".config", "opencode").exists():
        return "opencode"
    return "standalone"


def init_config(
    project_dir: Path,
    *,
    provider: str | None = None,
    base_url: str | None = None,
    api_key: str | None = None,
    model: str | None = None,
) -> None:
    """Initialize standalone SuperMedicine project configuration only."""
    logger.info(
        "Install stage=init-start project_dir=%s provider=%s model=%s api_key=%s",
        project_dir,
        provider or "",
        model or "",
        _redact(api_key),
    )
    normalized_provider = _require_complete_llm_config(
        provider=provider,
        base_url=base_url,
        api_key=api_key,
        model=model,
    )
    # Never snapshot or replace a user's entire data directory. Only the
    # config can be modified; existing policy and workspace data stay intact.
    project_dir = project_dir.expanduser().resolve()
    config_file = checked_target(project_dir, CONFIG_RELATIVE)
    checked_target(project_dir, INSTALL_RECORD_RELATIVE)
    policy = checked_target(project_dir, DEFAULT_POLICY_RELATIVE_PATH)
    config_dir = config_file.parent
    original = config_file.read_bytes() if config_file.is_file() else None
    new_policy = not policy.exists()
    created_dirs = [
        path for path in (config_dir / "agents", config_dir / "plugins", policy.parent, config_dir)
        if not path.exists()
    ]
    try:
        _refresh_existing_project_config(project_dir)
        write_llm_config(
            project_dir,
            provider=normalized_provider,
            base_url=base_url,
            api_key=api_key,
            model=model,
        )
        write_install_record(project_dir, mode="init")
    except Exception as exc:
        if original is None:
            config_file.unlink(missing_ok=True)
        elif not config_file.exists() or config_file.read_bytes() != original:
            _atomic_write(config_file, original)
        if new_policy:
            policy.unlink(missing_ok=True)
        for directory in created_dirs:
            with suppress(OSError):
                directory.rmdir()
        logger.error("初始化失败，已回滚更改: %s", type(exc).__name__)
        raise
    logger.info("初始化完成: %s", config_dir)
    logger.info("")
    logger.info("如果 'supermedicine' 命令不可用，请将以下目录添加到系统 PATH：")
    logger.info("  Windows:  %APPDATA%\\Python\\Python<版本>\\Scripts")
    logger.info("  Linux/macOS: ~/.local/bin")
    logger.info("或者使用 'python cli_entry.py' 代替 'supermedicine' 命令。")


def _log_exe_release_result(result: dict[str, Any]) -> None:
    """Log user-facing Exe release status with deterministic wording."""

    status = result.get("status", "unknown")
    target = result.get("target_path", "")
    reason = result.get("reason", "")
    if status == "copied":
        logger.info("桌面 Exe 释放完成: target=%s reason=%s", target, reason)
    elif status == "skipped":
        logger.info("桌面 Exe 释放跳过: target=%s reason=%s", target, reason)
    elif status == "dry-run":
        logger.info("桌面 Exe 释放 dry-run: target=%s reason=%s", target, reason)
    else:
        logger.info(
            "桌面 Exe 释放结果: status=%s target=%s reason=%s", status, target, reason
        )


def _log_payload_release_result(result: dict[str, Any]) -> None:
    """Log user-facing full release extraction status with deterministic wording."""

    status = result.get("status", "unknown")
    target = result.get("target_dir", "")
    reason = result.get("reason", "")
    files = result.get("file_count", "")
    if status == "copied":
        logger.info(
            "安装 Exe 程序文件释放完成: target=%s files=%s reason=%s",
            target,
            files,
            reason,
        )
    elif status == "skipped":
        logger.info("安装 Exe 程序文件释放跳过: target=%s reason=%s", target, reason)
    elif status == "dry-run":
        logger.info(
            "安装 Exe 程序文件释放 dry-run: target=%s files=%s reason=%s",
            target,
            files,
            reason,
        )
    else:
        logger.info(
            "安装 Exe 程序文件释放结果: status=%s target=%s files=%s reason=%s",
            status,
            target,
            files,
            reason,
        )


def _load_release_payload_to_directory() -> Any:
    """Lazily load shared release payload extraction support."""

    entrypoint_dir = _release_entrypoint_dir()
    bundled = getattr(sys, "_MEIPASS", None)
    bundled_payload = Path(bundled) / "release_payload" if bundled else None
    release_module = entrypoint_dir / "installer" / "exe_release.py"
    if not bundled and not release_module.is_file():
        raise SystemExit(
            "error: 安装 Exe 释放功能不可用: requires installer/exe_release.py or a bundled release payload. "
            "请重新下载完整发布包，或运行 CI 生成的 SuperMedicineInstaller.exe。"
        ) from None

    try:
        if bundled_payload is not None:
            bundled_module = bundled_payload / "installer" / "exe_release.py"
            if bundled_module.is_file():
                return _load_release_function_from_path(
                    bundled_module, "release_payload_to_directory"
                )
        return _load_release_function_from_path(
            release_module, "release_payload_to_directory"
        )
    except ModuleNotFoundError as exc:
        missing_module = exc.name or "installer.exe_release"
        raise SystemExit(
            "error: 安装 Exe 释放功能不可用: release package is incomplete "
            f"(missing Python module: {missing_module}). "
            "请重新下载完整发布包，或运行 CI 生成的 SuperMedicineInstaller.exe。"
        ) from None


def _release_entrypoint_dir() -> Path:
    """Return the release root for optional Exe helpers without falling through to unrelated packages."""

    bundle_root = getattr(sys, "_MEIPASS", None)
    if bundle_root and (Path(bundle_root) / "release_payload").is_dir():
        return Path(bundle_root) / "release_payload"
    script_path = Path(sys.argv[0]).resolve() if sys.argv and sys.argv[0] else None
    if script_path is not None and script_path.name.lower() in {
        "install_entry.py",
        "install.py",
        "supermedicineinstaller.exe",
    }:
        return script_path.parent
    return Path(__file__).resolve().parents[1]


def _load_release_function_from_path(release_module: Path, function_name: str) -> Any:
    """Load an optional release helper from an exact local file path."""

    spec = importlib.util.spec_from_file_location(
        "_supermedicine_installer_exe_release", release_module
    )
    if spec is None or spec.loader is None:
        raise ModuleNotFoundError("installer.exe_release")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return getattr(module, function_name)


def _desktop_plan(
    args: argparse.Namespace, project: Path, desktop: Path,
) -> tuple[list[tuple[Path, Path]], set[str] | None]:
    """Check every requested target before changing the old installation."""
    from installer.exe_release import normalize_target_filename

    if desktop.exists() and not desktop.is_dir():
        raise ComponentError(f"桌面路径不是目录: {desktop}")
    # A desktop-only preview has no ownership changes and may be run from
    # outside the destination project, including a relocated checkout.
    record = {} if args.exe_dry_run else _read_install_record(project)
    previous = record.get("artifacts")
    legacy = previous.get("binaries", []) if isinstance(previous, dict) else []
    binaries = record.get("binaries", legacy)
    if not isinstance(binaries, list) or any(not isinstance(item, str) for item in binaries):
        raise ComponentError("桌面安装记录无效。")
    owned: set[str] | None = None if args.exe_overwrite else set()
    files: list[tuple[Path, Path]] = []
    recorded = {project / item for item in binaries} if record.get("install_dir") == str(project) else set()
    for source, name in ((args.release_exe, args.exe_target_name),
                         (args.release_gui_exe, "SuperMedicineGUI.exe")):
        if not source:
            continue
        relative = Path(normalize_target_filename(name, source))
        target = checked_target(desktop, relative)
        if target == source or (target.exists() and not target.is_file()):
            raise ComponentError(f"无效的桌面目标: {target}")
        if owned is not None:
            if args.if_installed == "update" and target in recorded:
                owned.add(relative.as_posix())
            elif target.exists() and not args.exe_dry_run:
                raise ComponentError(f"桌面文件未授权覆盖: {target}。请检查 --exe-overwrite。")
        files.append((source, relative))
    return files, owned


@contextmanager
def _restore_metadata_on_failure(paths: list[Path]) -> Iterator[None]:
    """Retain only installer metadata in memory until both inventories commit."""
    before = {p: p.read_bytes() if p.is_file() else None for p in paths}
    try:
        yield
    except BaseException:
        for path, data in before.items():
            try:
                if data is None:
                    path.unlink(missing_ok=True)
                elif not path.is_file() or path.read_bytes() != data:
                    _atomic_write(path, data)
            except OSError:
                logger.exception("无法恢复安装元数据: %s", path)
        raise


def _extract_release_from_args(
    args: argparse.Namespace, register: Callable[[dict[str, Any]], None],
) -> dict[str, Any]:
    """Extract bundled/unified release payload and convert failures into CLI errors."""

    try:
        destination = args.extract_release_to.expanduser().resolve()
        previous = _read_install_record(destination)

        release_payload_to_directory = _load_release_payload_to_directory()
        result = release_payload_to_directory(
            target_dir=args.extract_release_to,
            source_root=args.release_payload_root,
            overwrite=args.extract_overwrite,
            dry_run=args.exe_dry_run,
            owned=_owned_files(previous, destination) if args.if_installed == "update" else None,
            on_copied=register,
        )
    except SystemExit:
        raise
    except Exception as exc:
        logger.error("安装 Exe 程序文件释放失败: %s", redact_sensitive(str(exc)))
        raise SystemExit(
            f"error: 安装 Exe 程序文件释放失败: {redact_sensitive(str(exc))}"
        ) from exc
    _log_payload_release_result(result)
    return result


def _resolve_project_dir(args: argparse.Namespace) -> Path:
    """Return where installer configuration should be written."""

    project_dir = getattr(args, "project_dir", None)
    if project_dir:
        return Path(project_dir).expanduser().resolve()
    extract_release_to = getattr(args, "extract_release_to", None)
    if extract_release_to:
        return Path(extract_release_to).expanduser().resolve()
    return Path.cwd()


def _check_release_inputs(args: argparse.Namespace) -> None:
    """Resolve both executables and the staged payload before an uninstall."""
    from installer.exe_release import resolve_exe_path, validate_release_payload_root

    try:
        source = None
        if args.extract_release_to:
            source = validate_release_payload_root(args.release_payload_root)
            destination = args.extract_release_to.expanduser().resolve()
            if destination.is_relative_to(source) or source.is_relative_to(destination):
                raise ValueError("请将程序安装到与源文件分开的目录。")
            _read_install_record(destination)
        for key in ("release_exe", "release_gui_exe"):
            requested = getattr(args, key)
            if not requested:
                continue
            if source is not None and not requested.is_absolute():
                if key == "release_gui_exe" and requested == Path("dist/SuperMedicineGUI.exe"):
                    requested = Path("SuperMedicineGUI.exe")
                requested = source / requested
            setattr(args, key, resolve_exe_path(requested).resolve())
    except (OSError, ValueError) as exc:
        raise SystemExit(f"error: {redact_sensitive(str(exc))}") from exc


def _resolve_desktop_collision_args(
    args: argparse.Namespace,
) -> tuple[Path | None, str | None]:
    if not (
        getattr(args, "release_gui_exe", None)
        or getattr(args, "release_exe", None)
    ):
        return None, None
    desktop_dir = getattr(args, "desktop_dir", None)
    if desktop_dir is None:
        desktop_dir = Path.home() / "Desktop"
    from installer.exe_release import normalize_target_filename

    target_name = "SuperMedicineGUI.exe"
    if args.release_exe:
        target_name = normalize_target_filename(args.exe_target_name, args.release_exe)
        if args.release_gui_exe:
            if target_name.casefold() == "supermedicinegui.exe":
                raise SystemExit("error: 两个桌面程序不能使用相同的文件名。")
            if (Path(desktop_dir).expanduser() / "SuperMedicineGUI.exe").exists():
                target_name = "SuperMedicineGUI.exe"
    return Path(desktop_dir).expanduser(), target_name


def _uninstall_existing_install(
    project_dir: Path, *, preserve_user_data: bool, confirmed_purge: bool = False
) -> dict[str, Any]:
    # Preservation is enforced in place. Do not copy credentials and the entire
    # research store to temporary storage just to uninstall program files.
    try:
        from uninstall_entry import uninstall
    except ImportError as exc:
        raise SystemExit(f"error: 卸载旧版本失败: uninstall_entry.py 不可用 ({exc})") from exc
    result = uninstall(
        Path(project_dir).expanduser().resolve(),
        force=preserve_user_data,
        yes=confirmed_purge,
        preserve_user_data=preserve_user_data,
    )
    if str(result.get("status", "")).startswith("removed-with-residuals"):
        raise SystemExit("旧版本卸载存在残留，已停止安装，请检查占用中的文件。")
    elif result.get("status") not in {"removed", "dry-run"}:
        raise SystemExit(f"error: 卸载旧版本未完成: {result.get('status')}")
    return result


def _refresh_existing_project_config(project_dir: Path) -> None:
    """Refresh installer-owned metadata around an existing config without rewriting secrets."""

    project_dir = Path(project_dir).expanduser().resolve()
    checked_target(project_dir, DEFAULT_POLICY_RELATIVE_PATH)
    config_dir = checked_target(project_dir, CONFIG_RELATIVE).parent
    config_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    for name in ("agents", "plugins"):
        checked_target(project_dir, CONFIG_RELATIVE.parent / name).mkdir(exist_ok=True)
    ensure_default_policy(project_dir, Path(__file__).resolve().parents[1])


def _enforce_existing_install_policy(
    args: argparse.Namespace, detection: ExistingInstallDetection, *, preflight: bool = False
) -> str:
    if not detection.installed:
        return "ignore"
    action = getattr(args, "if_installed", None)
    if action is None:
        raise SystemExit(
            "error: 检测到已有 SuperMedicine 安装；脚本模式请显式传入 "
            "--if-installed update|uninstall|fail|ignore"
        )
    if action == "fail":
        raise SystemExit(
            "error: 检测到已有 SuperMedicine 安装，按 --if-installed fail 退出"
        )
    if action == "ignore":
        return action
    if action == "uninstall":
        if not any(item.kind in {"config", "install-record"} for item in detection.evidence):
            raise SystemExit("error: 桌面或文件名冲突不能作为卸载项目的依据。")
        _read_install_record(detection.project_dir)
        if getattr(args, "preserve_user_data", False) == getattr(
            args, "remove_user_data", False
        ):
            raise SystemExit(
                "error: --if-installed uninstall 需要显式选择 --preserve-user-data 或 --remove-user-data"
            )
        if args.remove_user_data and not args.yes:
            raise SystemExit(
                "error: --remove-user-data 会删除全部工作区和本地数据，需要额外传入 --yes 确认"
            )
        if preflight:
            return action
        _uninstall_existing_install(
            detection.project_dir,
            preserve_user_data=bool(args.preserve_user_data),
            confirmed_purge=bool(args.remove_user_data and args.yes),
        )
        return action
    if action == "update":
        args.extract_overwrite = True
        return action
    raise SystemExit(f"error: unknown --if-installed action: {action}")


def _install_record_artifacts_from_results(
    *,
    payload_result: dict[str, Any] | None = None,
    exe_result: dict[str, Any] | None = None,
    gui_exe_result: dict[str, Any] | None = None,
    selected_components: list[str] | None = None,
) -> dict[str, Any]:
    artifacts: dict[str, Any] = {
        "created_paths": [".supermedicine"],
        "config_dirs": [".supermedicine"],
        "user_data_paths": [".supermedicine", "workspaces"],
    }
    if payload_result and payload_result.get("status") == "copied":
        artifacts["payload_dir"] = payload_result.get("target_dir")
        payload_files = payload_result.get("payload_files")
        if isinstance(payload_files, list):
            artifacts["payload_files"] = [
                str(path) for path in payload_files if str(path).strip()
            ]
    binaries = [
        result.get("target_path")
        for result in (exe_result, gui_exe_result)
        if result and result.get("status") == "copied" and result.get("target_path")
    ]
    if binaries:
        artifacts["binaries"] = binaries
    if selected_components:
        artifacts["installed_components"] = list(selected_components)
    return artifacts


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="SuperMedicine 安装器：初始化配置、释放程序文件、复制桌面 Exe。",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=(
            "常用示例:\n"
            "  python install_entry.py\n"
            "  python install_entry.py --init --interactive\n"
            "  统一安装示例:\n"
            "  python install_entry.py --unified-install --release-exe dist/SuperMedicine.exe --provider openai --base-url https://api.openai.com/v1 --model gpt-4o-mini\n"
            "  python install.py --extract-release-to C:\\SuperMedicine --init --project-dir C:\\SuperMedicine ...\n\n"
            "说明:\n"
            "  --init 默认只初始化配置；只有显式 --release-exe 才复制桌面 Exe。\n"
            "  --release-exe 默认查找 dist/SuperMedicine.exe，并兼容 Dist/SuperMedicine.exe 或根目录 SuperMedicine.exe。\n"
            "  测试/CI 请使用 --desktop-dir <tmp> 或 --exe-dry-run，避免写入真实桌面。"
        ),
    )
    parser.add_argument(
        "--detect", action="store_true", help="检测可选 OpenCode/Claude Code 适配器"
    )
    parser.add_argument(
        "--init",
        action="store_true",
        help="初始化 .supermedicine 配置；脚本模式需提供完整 LLM 配置",
    )
    parser.add_argument(
        "--unified-install",
        action="store_true",
        help="初始化配置并复制桌面 Exe；必须同时提供 --release-exe",
    )
    parser.add_argument(
        "--provider",
        help="LLM provider 名称，如 openai、anthropic、deepseek 或自定义兼容网关",
    )
    parser.add_argument("--base-url", help="LLM Base URL；也可用 SM_LLM_BASE_URL")
    parser.add_argument(
        "--api-key", help="LLM API key；也可用 SM_LLM_API_KEY 或 provider 专用环境变量"
    )
    parser.add_argument("--model", help="默认 LLM model；也可用 SM_LLM_MODEL")
    parser.add_argument(
        "--llm-config",
        type=Path,
        help="读取包含 llm.provider / llm.providers 的 YAML 配置",
    )
    parser.add_argument(
        "--interactive", action="store_true", help="在初始化时交互填写 LLM 配置"
    )
    parser.add_argument(
        "--project-dir",
        type=Path,
        help=".supermedicine 初始化目录；默认使用 --extract-release-to 或当前目录",
    )
    parser.add_argument(
        "--release-exe",
        type=Path,
        nargs="?",
        const=Path("dist") / "SuperMedicine.exe",
        help="复制指定 Exe 到桌面；不带值时默认 dist/SuperMedicine.exe，并兼容 Dist/ 或根目录 Exe",
    )
    parser.add_argument(
        "--desktop-dir", type=Path, help="指定桌面目录；测试/CI 用于避免真实桌面"
    )
    parser.add_argument(
        "--exe-target-name", help="桌面 Exe 文件名；默认使用源文件名并规范为 .exe"
    )
    parser.add_argument(
        "--exe-overwrite", action="store_true", help="允许替换未登记的同名桌面 Exe，默认遇到冲突停止"
    )
    parser.add_argument(
        "--exe-dry-run",
        action="store_true",
        help="仅显示将执行的 Exe 释放动作，不复制文件",
    )
    parser.add_argument(
        "--extract-release-to",
        type=Path,
        help="释放完整发布 payload 到目录；供独立安装 Exe 使用",
    )
    parser.add_argument(
        "--release-payload-root",
        type=Path,
        help="指定发布 payload 来源；默认使用 PyInstaller 内置 payload 或当前发布根目录",
    )
    parser.add_argument(
        "--extract-overwrite", action="store_true", help="释放 payload 时覆盖已有文件"
    )
    parser.add_argument(
        "--if-installed",
        choices=("update", "uninstall", "fail", "ignore"),
        help="脚本模式检测到已有安装时的处理: update 覆盖安装器拥有的产物并保留用户数据；uninstall 先卸载；fail 安全退出；ignore 跳过检测保护",
    )
    parser.add_argument(
        "--preserve-user-data",
        action="store_true",
        help="配合 --if-installed uninstall 使用：卸载旧版本时保留用户数据",
    )
    parser.add_argument(
        "--remove-user-data",
        action="store_true",
        help="配合 --if-installed uninstall --yes 使用：删除工作区、配置和记录的用户数据",
    )
    parser.add_argument(
        "--yes",
        action="store_true",
        help="确认 --if-installed uninstall --remove-user-data 的不可逆数据删除",
    )
    parser.add_argument(
        "--release-gui-exe",
        type=Path,
        nargs="?",
        const=Path("dist") / "SuperMedicineGUI.exe",
        help="Release the GUI executable to the desktop",
    )
    return parser


def _run_scripted_installer(
    args: argparse.Namespace,
    parser: argparse.ArgumentParser,
    argv: list[str] | None,
) -> None:
    if args.preserve_user_data and args.remove_user_data:
        parser.error(
            "--preserve-user-data and --remove-user-data are mutually exclusive"
        )
    if args.exe_dry_run and args.if_installed == "uninstall":
        parser.error("--exe-dry-run cannot be combined with --if-installed uninstall")
    if not (argv if argv is not None else sys.argv[1:]):
        _run_interactive_installer()
        return
    run_init = args.init or args.unified_install
    if args.unified_install and not args.release_exe:
        parser.error(
            "--unified-install requires --release-exe <path-to-SuperMedicine.exe>"
        )
    if args.unified_install and args.release_gui_exe is None:
        args.release_gui_exe = Path("dist") / "SuperMedicineGUI.exe"
    if args.detect:
        logger.info("Detected platform: %s", detect_platform())
        return
    scripted_project_dir = _resolve_project_dir(args)
    payload_dir = args.extract_release_to.expanduser().resolve() if args.extract_release_to else None
    if payload_dir and payload_dir != scripted_project_dir and args.if_installed == "uninstall":
        parser.error("分离的配置和程序目录不能共用 --if-installed uninstall，请分别处理。")
    desktop_dir, exe_target_name = _resolve_desktop_collision_args(args)
    detection = detect_existing_install(
        scripted_project_dir,
        desktop_dir=desktop_dir,
        exe_target_name=exe_target_name,
        include_project=bool(run_init or args.extract_release_to),
        include_payload=payload_dir == scripted_project_dir,
    )
    if payload_dir and payload_dir != scripted_project_dir:
        payload_detection = detect_existing_install(payload_dir)
        if payload_detection.installed:
            detection = payload_detection
    # Resolve prompts and check replacement inputs before removing any files.
    install_policy_action = _enforce_existing_install_policy(args, detection, preflight=True)
    if run_init:
        imported_config = (
            _load_llm_config_file(args.llm_config) if args.llm_config else {}
        )
        provider = _resolve_install_value("provider", args.provider) or cast(
            str | None, imported_config.get("provider")
        )
        base_url = _resolve_install_value("base_url", args.base_url) or cast(
            str | None, imported_config.get("base_url")
        )
        model = _resolve_install_value("model", args.model) or cast(
            str | None, imported_config.get("model")
        )
        normalized_provider = _normalize_provider(provider)
        api_key = _resolve_api_key(normalized_provider, args.api_key, base_url=base_url)
        if not api_key and base_url == imported_config.get("base_url"):
            api_key = cast(str | None, imported_config.get("api_key"))
        if args.interactive:
            prompted_config = _collect_interactive_llm_config(
                provider=normalized_provider,
                base_url=base_url,
                api_key=api_key,
                model=model,
            )
            normalized_provider = cast(str | None, prompted_config.get("provider"))
            base_url = cast(str | None, prompted_config.get("base_url"))
            model = cast(str | None, prompted_config.get("model"))
            api_key = cast(str | None, prompted_config.get("api_key"))
        if not (args.if_installed == "update" and (scripted_project_dir / CONFIG_RELATIVE).is_file()):
            _require_complete_llm_config(
                provider=normalized_provider, base_url=base_url, api_key=api_key, model=model,
            )
    if args.extract_release_to or args.release_exe or args.release_gui_exe:
        _check_release_inputs(args)
    desktop_files: list[tuple[Path, Path]] = []
    owned: set[str] | None = None
    if desktop_dir is not None:
        desktop_dir = desktop_dir.resolve()
        try:
            desktop_files, owned = _desktop_plan(args, scripted_project_dir, desktop_dir)
        except (OSError, ValueError) as exc:
            raise SystemExit(f"error: {redact_sensitive(str(exc))}") from exc
    if install_policy_action == "uninstall":
        if any(src.is_relative_to(scripted_project_dir) for src, _ in desktop_files):
            raise SystemExit("error: 请将安装源文件保存在待卸载目录之外。")
        _enforce_existing_install_policy(args, detection)

    def finish(payload: dict[str, Any] | None = None) -> None:
        binaries = [
            desktop_dir / rel for _, rel in desktop_files
            if desktop_dir is not None and not args.exe_dry_run
        ]
        metadata: list[Path] = []
        if run_init or binaries:
            metadata.append(checked_target(scripted_project_dir, INSTALL_RECORD_RELATIVE))
        if run_init:
            metadata.extend(checked_target(scripted_project_dir, rel)
                            for rel in (CONFIG_RELATIVE, DEFAULT_POLICY_RELATIVE_PATH))
        if payload and payload_dir:
            metadata.append(checked_target(payload_dir, INSTALL_RECORD_RELATIVE))
        with _restore_metadata_on_failure(metadata):
            if run_init:
                if install_policy_action == "update" and (scripted_project_dir / CONFIG_RELATIVE).is_file():
                    _refresh_existing_project_config(scripted_project_dir)
                else:
                    init_config(
                        scripted_project_dir, provider=normalized_provider, base_url=base_url,
                        api_key=api_key, model=model,
                    )
                logger.info("安装初始化结果: .supermedicine=%s", scripted_project_dir / ".supermedicine")
            mode = "update" if install_policy_action == "update" else "init"
            if payload and payload_dir and payload_dir != scripted_project_dir:
                write_install_record(
                    payload_dir, artifacts=_install_record_artifacts_from_results(payload_result=payload),
                    mode=mode,
                )
                payload = None
            if run_init or binaries or payload:
                artifacts = _install_record_artifacts_from_results(payload_result=payload)
                if binaries:
                    artifacts["binaries"] = binaries
                write_install_record(scripted_project_dir, artifacts=artifacts, mode=mode)

    def install_payload(_result: dict[str, Any] | None = None) -> None:
        if args.extract_release_to:
            result = _extract_release_from_args(args, finish)
            if result["status"] == "skipped":
                raise SystemExit("error: 目标目录已有文件，未完成安装。")
            if result["status"] == "copied":
                return  # finish ran inside the payload rollback boundary.
        finish()

    if desktop_dir is not None:
        # Keep both desktop backups until the payload and its records are durable.
        try:
            result = copy_install_files(
                desktop_dir, desktop_files, {}, overwrite=True, dry_run=args.exe_dry_run,
                owned=None if args.exe_dry_run else owned, on_copied=install_payload,
            )
            if args.exe_dry_run:
                install_payload()
        except (OSError, ValueError) as exc:
            raise SystemExit(f"error: 桌面 Exe 释放失败: {redact_sensitive(str(exc))}") from exc
        for _, relative in desktop_files:
            _log_exe_release_result({**result, "target_path": desktop_dir / relative})
    elif args.extract_release_to or run_init:
        install_payload()
    else:
        parser.print_help()


def main(argv: list[str] | None = None) -> None:
    _configure_stdio_errors()
    configure_console()
    parser = _build_parser()
    args = parser.parse_args(argv)
    _run_scripted_installer(args, parser, argv)


__all__ = [
    "DEFAULT_CONFIG",
    "INSTALL_ENV_NAMES",
    "PROVIDER_ENV_NAMES",
    "ExistingInstallDetection",
    "ExistingInstallEvidence",
    "detect_platform",
    "detect_existing_install",
    "init_config",
    "main",
    "write_install_record",
    "write_llm_config",
    "_normalize_provider",
    "_resolve_api_key",
    "_resolve_install_value",
]

if __name__ == "__main__":
    try:
        main()
    except ValueError as exc:
        raise SystemExit(f"error: {exc}") from exc
