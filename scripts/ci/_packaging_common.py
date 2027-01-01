"""Shared packaging logic for CI build scripts."""

from __future__ import annotations

import json
import shutil
from pathlib import Path

REPOSITORY_ROOT = Path(__file__).resolve().parents[2]

# Each entry is a destination relative to the payload or ZIP root.
# All build jobs put their executables directly under dist/.
PAYLOAD_EXECUTABLES = ("dist/SuperMedicine.exe", "SuperMedicineGUI.exe")
RELEASE_EXECUTABLES = (
    *PAYLOAD_EXECUTABLES,
    "SuperMedicineInstaller.exe",
    "SuperMedicineNative.exe",
)

EXCLUDED_DIR_NAMES = {
    "__pycache__",
    "node_modules",
    ".supermedicine",
    "workspaces",
    ".git",
    ".pytest_cache",
    ".ruff_cache",
    ".mypy_cache",
    ".pytest-tmp",
    ".pytest_tmp",
}
EXCLUDED_FILE_NAMES = {".env"}
EXCLUDED_SUFFIXES = {".pyc", ".pyo", ".tmp", ".token"}

INCLUDE_FILES = [
    "cli_entry.py",
    "gui_entry.py",
    "gui_standalone.py",
    "MANIFEST.in",
    "setup.py",
    "scripts/packaging_hooks.py",
    "install.py",
    "install_entry.py",
    "uninstall_entry.py",
    "pyproject.toml",
    "package.json",
    "package-lock.json",
    "requirements.txt",
    "install.json",
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "README.md",
    "README.zh-CN.md",
    "feature_manifest.json",
    "CHANGELOG.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
    "docs/guides/INSTALL.md",
    "assets/logo.ico",
]
INCLUDE_DIRS = [
    "cli",
    "core",
    "desktop",
    "permission",
    "agents",
    "plugins",
    "adapters",
    "installer",
]


def copy_executables(root: Path, target: Path, members: tuple[str, ...]) -> None:
    """Stage regular, nonempty build outputs in their distribution layout."""
    dist = root.resolve() / "dist"
    for member in members:
        if member not in RELEASE_EXECUTABLES:
            raise ValueError(f"Unknown release executable: {member}")
        source = dist / Path(member).name
        if (
            source.is_symlink()
            or not source.is_file()
            or source.resolve() != source
            or not source.stat().st_size
        ):
            raise SystemExit(f"Missing or invalid CI executable: dist/{source.name}")
        destination = target / member
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, destination)


def should_exclude(path: Path) -> bool:
    """Return True if this path should be excluded from packaging."""
    if set(path.parts) & EXCLUDED_DIR_NAMES:
        return True
    if path.name in EXCLUDED_FILE_NAMES or path.name.startswith(".env."):
        return True
    if path.suffix in EXCLUDED_SUFFIXES:
        return True
    return path.name.endswith(("~", ".log"))


def copy_include_files(root: Path, target: Path) -> None:
    """Copy INCLUDE_FILES from root to target, respecting exclusions."""
    manifest = json.loads((root / "install.json").read_text(encoding="utf-8"))
    docs = [name for name in manifest["components"]["cli"]["files"] if name.startswith("docs/")]
    for relative in dict.fromkeys([*INCLUDE_FILES, *docs]):
        source = root / relative
        if ".." in Path(relative).parts or source.resolve() != root.resolve() / relative:
            raise ValueError(f"Invalid release resource: {relative}")
        if source.is_file() and not should_exclude(Path(relative)):
            dest = target / relative
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, dest)


def copy_include_dirs(root: Path, target: Path) -> None:
    """Recursively copy INCLUDE_DIRS from root to target, respecting exclusions."""
    for relative_dir in INCLUDE_DIRS:
        source_dir = root / relative_dir
        if not source_dir.exists():
            continue
        for source in source_dir.rglob("*"):
            relative = source.relative_to(root)
            if source.is_symlink() or should_exclude(relative):
                continue
            dest = target / relative
            if source.is_dir():
                dest.mkdir(parents=True, exist_ok=True)
            else:
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(source, dest)
