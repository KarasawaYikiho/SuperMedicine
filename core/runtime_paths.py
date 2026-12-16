"""Resolve writable project data separately from bundled resources."""

from __future__ import annotations

import json
import os
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Mapping, cast


@dataclass(frozen=True, slots=True)
class RuntimePaths:
    project_root: Path
    data_root: Path
    config_path: Path
    resource_root: Path
    executable_root: Path

    @classmethod
    def resolve_for_command(cls) -> RuntimePaths:
        """Preserve project-oriented commands without writing into a wheel.

        Source commands historically target the working directory. Installed
        commands can also open a local project, but otherwise share the desktop
        user-data location. SM_CONFIG redirects state, not workspace ownership.
        """
        if os.environ.get("SM_PROJECT_ROOT"):
            return cls.resolve()
        cwd = Path.cwd()
        packaged = getattr(sys, "frozen", False) or _is_installed_distribution(
            Path(__file__).resolve().parents[1]
        )
        if (
            not packaged
            or (cwd / ".supermedicine" / "config.yaml").is_file()
            or (cwd / ".supermedicine" / "install-record.json").is_file()
            or any((cwd / "workspaces").glob("*/workspace.yaml"))
        ):
            return cls.resolve(project_root=cwd)
        if os.environ.get("SM_CONFIG"):
            # Merely creating an external config must not move workspaces
            # between the first and the second invocation.
            default = cls.resolve(environ={**os.environ, "SM_CONFIG": ""})
            return cls.resolve(project_root=default.project_root)
        return cls.resolve()

    @classmethod
    def resolve(
        cls,
        project_root: str | Path | None = None,
        *,
        source_root: str | Path | None = None,
        install_record: str | Path | None = None,
        config_path: str | Path | None = None,
        frozen: bool | None = None,
        bundle_root: str | Path | None = None,
        executable: str | Path | None = None,
        platform: str | None = None,
        environ: Mapping[str, str] | None = None,
    ) -> RuntimePaths:
        env = os.environ if environ is None else environ
        is_frozen = bool(getattr(sys, "frozen", False)) if frozen is None else frozen
        source = _absolute(source_root or Path(__file__).parents[1])
        executable_path = _absolute(executable or sys.executable)
        if executable is None and not is_frozen:
            executable_root = source
        else:
            executable_root = (
                executable_path if executable_path.is_dir() else executable_path.parent
            )
        resource_root = (
            _absolute(
                cast(str | Path, bundle_root or getattr(sys, "_MEIPASS", source))
            )
            if is_frozen
            else source
        )

        record = Path(install_record) if install_record else executable_root / ".supermedicine" / "install-record.json"
        config_override = config_path or env.get("SM_CONFIG")
        discovery_config = (
            Path(config_override)
            if config_override
            else executable_root / ".supermedicine" / "config.yaml"
        )
        selected = (
            project_root
            or env.get("SM_PROJECT_ROOT")
            or _project_from_record(record)
            or (
                _installed_cli_project(executable_path)
                if is_frozen and install_record is None else None
            )
            or _project_from_config(discovery_config)
            or _default_project_root(
                is_frozen or _is_installed_distribution(source),
                platform or sys.platform,
                env,
                source,
            )
        )
        project = _absolute(cast(str | Path, selected))
        config = _absolute(config_override) if config_override else project / ".supermedicine" / "config.yaml"
        return cls(
            project_root=project,
            data_root=config.parent,
            config_path=config,
            resource_root=resource_root,
            executable_root=executable_root,
        )


def _absolute(path: str | Path) -> Path:
    return Path(path).expanduser().resolve()


def _installed_cli_project(executable: Path) -> Path | None:
    """The Windows CLI lives one level below the GUI and its install record."""
    if (
        executable.name.casefold() != "supermedicine.exe"
        or executable.parent.name.casefold() != "dist"
    ):
        return None
    root = executable.parent.parent
    record = root / ".supermedicine" / "install-record.json"
    if record.resolve() != record or _project_from_record(record) != root:
        return None
    return root


def _project_from_record(record_path: Path) -> Path | None:
    try:
        record = json.loads(record_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    install_dir = record.get("install_dir") if isinstance(record, dict) else None
    if not isinstance(install_dir, str) or not install_dir.strip():
        return None
    try:
        candidate = Path(install_dir)
        if candidate.is_absolute() and candidate.is_dir():
            return candidate.resolve()
    except (OSError, ValueError, RuntimeError):
        return None
    return None


def _project_from_config(config_path: Path) -> Path | None:
    if not config_path.is_file():
        return None
    parent = config_path.parent
    return parent.parent if parent.name == ".supermedicine" else parent


def _is_installed_distribution(source_root: Path) -> bool:
    """Wheel metadata is next to the packages, unlike an editable checkout."""
    return any(path.is_dir() for path in source_root.glob("supermedicine-*.dist-info"))


def _default_project_root(
    packaged: bool,
    platform: str,
    environ: Mapping[str, str],
    source_root: Path,
) -> Path:
    if not packaged:
        return source_root
    if platform == "win32":
        local_app_data = environ.get("LOCALAPPDATA")
        if not local_app_data:
            profile = (
                Path(environ["USERPROFILE"])
                if environ.get("USERPROFILE")
                else Path.home()
            )
            local_app_data = str(profile / "AppData" / "Local")
        return Path(local_app_data) / "SuperMedicine"
    home = Path(environ.get("HOME") or Path.home())
    if platform == "darwin":
        return home / "Library" / "Application Support" / "SuperMedicine"
    xdg_data = Path(environ["XDG_DATA_HOME"]) if environ.get("XDG_DATA_HOME") else None
    data_dir = xdg_data if xdg_data is not None and xdg_data.is_absolute() else home / ".local" / "share"
    return data_dir / "SuperMedicine"


__all__ = ["RuntimePaths"]
