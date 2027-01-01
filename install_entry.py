#!/usr/bin/env python3
"""Stable installer entrypoint with a dependency-light initialization fallback."""

from __future__ import annotations

import argparse
import ipaddress
import json
import os
import shutil
import sys
from pathlib import Path
from types import ModuleType
from typing import Any
from urllib.parse import urlsplit

_entrypoint: ModuleType | None
_FALLBACK_ENV_NAMES = {
    "provider": "SM_LLM_PROVIDER",
    "base_url": "SM_LLM_BASE_URL",
    "api_key": "SM_LLM_API_KEY",
    "model": "SM_LLM_MODEL",
}
# Never silently combine an incomplete extracted directory with an unrelated
# package from site-packages. Only the local installer owns this payload.
if (
    Path(__file__).resolve().parent / "installer" / "entrypoint.py"
).is_file() or getattr(sys, "frozen", False):
    from installer import entrypoint as _imported_entrypoint

    _entrypoint = _imported_entrypoint
else:
    _entrypoint = None


def _fallback_local_url(value: str | None) -> bool:
    """Recognize loopback even in bootstrap archives without the provider module."""
    try:
        url = urlsplit(value or "")
        if (
            not value or url.scheme not in {"http", "https"} or not url.hostname
            or url.username is not None or url.port == 0 or url.query or url.fragment
            or "\\" in value or any(ch.isspace() or ord(ch) < 32 for ch in value)
        ):
            return False
        return url.hostname == "localhost" or ipaddress.ip_address(url.hostname).is_loopback
    except ValueError:
        return False


def _fallback_init_config(
    project_dir: Path,
    *,
    provider: str | None = None,
    base_url: str | None = None,
    api_key: str | None = None,
    model: str | None = None,
) -> None:
    """Create a minimal, valid project config when installer extras are absent."""
    supplied = (provider, base_url, api_key, model)
    if any(supplied) and not (provider and base_url and model and (api_key or _fallback_local_url(base_url))):
        raise ValueError(
            "provider, base URL, API key, and model must be provided together"
        )

    config: dict[str, Any] = {
        "permission": {"mode": "confirm"},
        "runtime": {
            "harness": {"required": True, "enabled": True},
            "rag": {"required": True, "enabled": True},
        },
    }
    if provider:
        config["llm"] = {
            "provider": provider,
            "providers": {
                provider: {
                    "base_url": base_url,
                    **({"api_key": api_key} if api_key else {}),
                    "model": model,
                }
            },
        }

    config_dir = Path(project_dir).resolve() / ".supermedicine"
    config_path = config_dir / "config.yaml"
    if config_path.resolve() != config_path or config_path.exists():
        raise ValueError("refusing to overwrite an existing or linked configuration")
    config_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    try:
        fd = os.open(config_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    except FileExistsError as exc:
        raise ValueError("refusing to overwrite an existing or linked configuration") from exc
    with os.fdopen(fd, "w", encoding="utf-8") as stream:
        json.dump(config, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    (config_dir / "agents").mkdir(exist_ok=True)
    (config_dir / "plugins").mkdir(exist_ok=True)


def _fallback_resolve_install_value(name: str, explicit: str | None) -> str | None:
    if explicit:
        return explicit
    env_name = _FALLBACK_ENV_NAMES.get(name)
    return os.environ.get(env_name) if env_name else None


def _fallback_normalize_provider(provider: str | None) -> str | None:
    normalized = (provider or "").strip().lower()
    return normalized or None


def _fallback_resolve_api_key(provider: str | None, explicit: str | None) -> str | None:
    if explicit:
        return explicit
    normalized = (provider or "").upper().replace("-", "_")
    if normalized:
        provider_key = os.environ.get(f"{normalized}_API_KEY")
        if provider_key:
            return provider_key
    return os.environ.get("SM_LLM_API_KEY")


def _fallback_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="SuperMedicine installer fallback for project initialization"
    )
    parser.add_argument("--init", action="store_true", help="initialize configuration")
    parser.add_argument("--interactive", action="store_true")
    parser.add_argument("--project-dir", type=Path, default=Path.cwd())
    parser.add_argument("--provider")
    parser.add_argument("--base-url")
    parser.add_argument("--api-key")
    parser.add_argument("--model")
    parser.add_argument("--release-exe", type=Path)
    parser.add_argument("--release-gui-exe", type=Path)
    parser.add_argument("--desktop-dir", type=Path)
    parser.add_argument("--exe-target-name")
    parser.add_argument("--exe-overwrite", action="store_true")
    parser.add_argument("--exe-dry-run", action="store_true")
    return parser


def _fallback_interactive() -> None:
    project_text = input("Installation directory [current]: ").strip()
    project_dir = Path(project_text) if project_text else Path.cwd()
    print(f"SuperMedicine installation directory: {project_dir.resolve()}")
    raise ValueError(
        "Incomplete SuperMedicine package: extract the full archive including installer/ first."
    )


def _fallback_main(argv: list[str] | None = None) -> None:
    parser = _fallback_parser()
    args = parser.parse_args(argv)
    if (argv is None and len(sys.argv) == 1) or args.interactive:
        _fallback_interactive()
        return
    if args.init:
        _fallback_init_config(
            args.project_dir,
            provider=args.provider,
            base_url=args.base_url,
            api_key=args.api_key,
            model=args.model,
        )
        print(f"Initialized: {args.project_dir / '.supermedicine'}")
    releases = (
        ("--release-exe", args.release_exe),
        ("--release-gui-exe", args.release_gui_exe),
    )
    for option, requested_source in releases:
        if requested_source is None:
            continue
        source = requested_source.expanduser().resolve()
        if not source.is_file():
            parser.error(f"{option} source does not exist: {source}")
        destination_dir = args.desktop_dir or (Path.home() / "Desktop")
        target_name = (
            "SuperMedicineGUI.exe"
            if option == "--release-gui-exe"
            else args.exe_target_name or source.name
        )
        if (
            not target_name
            or any(c in target_name for c in "/\\:")
            or target_name in (".", "..")
        ):
            parser.error("invalid executable filename")
        destination = destination_dir.resolve() / target_name
        if destination.resolve() != destination or (
            destination.is_file() and destination.stat().st_nlink > 1
        ):
            parser.error("unsafe executable target")
        if args.exe_dry_run:
            print(f"Release dry-run: {source} -> {destination}")
        else:
            destination_dir.mkdir(parents=True, exist_ok=True)
            if destination.exists() and not args.exe_overwrite:
                parser.error(f"release target already exists: {destination}")
            shutil.copy2(source, destination)
            print(f"Released: {destination}")


if _entrypoint is not None:
    globals().update(
        {
            name: getattr(_entrypoint, name)
            for name in dir(_entrypoint)
            if not (name.startswith("__") and name.endswith("__"))
        }
    )


def init_config(
    project_dir: Path,
    *,
    provider: str | None = None,
    base_url: str | None = None,
    api_key: str | None = None,
    model: str | None = None,
) -> None:
    if _entrypoint is not None:
        _entrypoint.init_config(
            project_dir,
            provider=provider,
            base_url=base_url,
            api_key=api_key,
            model=model,
        )
        return
    _fallback_init_config(
        project_dir,
        provider=provider,
        base_url=base_url,
        api_key=api_key,
        model=model,
    )


def _normalize_provider(provider: str | None) -> str | None:
    if _entrypoint is not None:
        return _entrypoint._normalize_provider(provider)
    return _fallback_normalize_provider(provider)


def _resolve_api_key(
    provider: str | None, explicit: str | None, *, base_url: str | None = None,
) -> str | None:
    if _entrypoint is not None:
        return _entrypoint._resolve_api_key(provider, explicit, base_url=base_url)
    if _fallback_local_url(base_url):
        return explicit
    return _fallback_resolve_api_key(provider, explicit)


def _resolve_install_value(name: str, explicit: str | None) -> str | None:
    if _entrypoint is not None:
        return _entrypoint._resolve_install_value(name, explicit)
    return _fallback_resolve_install_value(name, explicit)


def main(argv: list[str] | None = None) -> None:
    if _entrypoint is not None:
        _entrypoint.main(argv)
        return
    _fallback_main(argv)


__all__ = [
    name for name in globals() if not (name.startswith("__") and name.endswith("__"))
]

if __name__ == "__main__":
    try:
        main()
    except ValueError as exc:
        raise SystemExit(f"error: {exc}") from exc
