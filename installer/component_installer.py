"""Component-based installation logic for SuperMedicine.

This module provides the core logic for componentized installation,
decoupled from any GUI or CLI presentation layer.  Both script-mode
and GUI-mode installers call into these functions.

Usage::

    from installer.component_installer import (
        load_components,
        get_default_selection,
        validate_selection,
        install_components,
        get_component_files,
    )

    components = load_components("install.json")
    default = get_default_selection(components)
    validate_selection(components, selected)
    install_components(components, selected, install_path, source_root)
"""

from __future__ import annotations

import json
import logging
import os
import shutil
import stat
import tempfile
from collections.abc import Callable
from dataclasses import dataclass, replace
from pathlib import Path, PureWindowsPath
from typing import Any

logger = logging.getLogger(__name__)


# ---------------------------------------------------------------------------
# Data model
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class ComponentDef:
    """Immutable definition of a single installable component.

    Attributes:
        name: Unique component identifier (e.g. ``"cli"``, ``"web"``).
        description: Human-readable description shown in selection UIs.
        required: When ``True`` the component cannot be deselected.
        default: Whether the component is selected by default.
        files: List of relative paths (directories or files) that belong
            to this component.  Directories end with ``/``.
        dependencies: Names of other components that must be selected
            whenever this component is selected.
    """

    name: str
    description: str
    required: bool = False
    default: bool = False
    files: tuple[str, ...] = ()
    dependencies: tuple[str, ...] = ()


class ComponentError(ValueError):
    """Raised when a component selection or installation request is invalid."""


# ---------------------------------------------------------------------------
# Loading
# ---------------------------------------------------------------------------


def load_components(config_path: str | os.PathLike[str]) -> dict[str, ComponentDef]:
    """Load component definitions from an ``install.json`` file.

    Parameters:
        config_path: Path to the JSON configuration file that contains a
            top-level ``"components"`` mapping.

    Returns:
        A dict mapping component name to :class:`ComponentDef`.

    Raises:
        FileNotFoundError: If *config_path* does not exist.
        KeyError: If the file has no ``"components"`` key.
        ComponentError: If a component entry is malformed.
    """

    path = Path(config_path)
    if not path.is_file():
        raise FileNotFoundError(f"配置文件不存在: {path}")

    with open(path, encoding="utf-8") as fh:
        data: dict[str, Any] = json.load(fh)

    if not isinstance(data, dict):
        raise ComponentError("组件清单必须是 JSON 对象。")
    raw_components = data.get("components")
    if not isinstance(raw_components, dict):
        raise KeyError(f"配置文件缺少 'components' 字段: {path}")

    components: dict[str, ComponentDef] = {}
    for name, entry in raw_components.items():
        if not isinstance(entry, dict):
            raise ComponentError(
                f"组件 '{name}' 的定义必须是字典，实际类型: {type(entry).__name__}"
            )

        comp_name = entry.get("name", name)
        if comp_name != name:
            raise ComponentError(f"组件键名 '{name}' 与内部 name '{comp_name}' 不一致")

        description = str(entry.get("description", ""))
        required = entry.get("required", False)
        default = entry.get("default", False)
        if not isinstance(required, bool) or not isinstance(default, bool):
            raise ComponentError(f"组件 '{name}' 的 required 和 default 必须是布尔值")

        raw_files = entry.get("files", [])
        if not isinstance(raw_files, list):
            raise ComponentError(
                f"组件 '{name}' 的 files 必须是列表，实际类型: {type(raw_files).__name__}"
            )
        if not all(isinstance(f, str) and f.strip() for f in raw_files):
            raise ComponentError(f"组件 '{name}' 的文件路径必须是非空字符串")
        files = tuple(raw_files)

        raw_deps = entry.get("dependencies", [])
        if not isinstance(raw_deps, list):
            raise ComponentError(
                f"组件 '{name}' 的 dependencies 必须是列表，实际类型: {type(raw_deps).__name__}"
            )
        if not all(isinstance(d, str) and d.strip() for d in raw_deps):
            raise ComponentError(f"组件 '{name}' 的依赖必须是非空字符串")
        dependencies = tuple(raw_deps)

        components[name] = ComponentDef(
            name=comp_name,
            description=description,
            required=required,
            default=default,
            files=files,
            dependencies=dependencies,
        )

    return components


# ---------------------------------------------------------------------------
# Default selection
# ---------------------------------------------------------------------------


def get_default_selection(components: dict[str, ComponentDef]) -> list[str]:
    """Return the list of component names that are selected by default.

    A component is included when its ``default`` flag is ``True`` **or**
    when it is ``required`` (required components are always selected).

    The returned list is sorted alphabetically for determinism.
    """

    return sorted(
        name for name, comp in components.items() if comp.default or comp.required
    )


# ---------------------------------------------------------------------------
# Validation
# ---------------------------------------------------------------------------


def validate_selection(
    components: dict[str, ComponentDef],
    selected: list[str],
) -> None:
    """Validate that *selected* is a legal subset of *components*.

    Rules:
    1. Every name in *selected* must exist in *components*.
    2. All ``required`` components must appear in *selected*.
    3. For every selected component, its ``dependencies`` must also
       appear in *selected*.

    Raises:
        ComponentError: If any rule is violated.
    """

    known = set(components.keys())
    selected_set = set(selected)

    # Rule 1: unknown names
    unknown = selected_set - known
    if unknown:
        raise ComponentError(
            f"选择了未知组件: {', '.join(sorted(unknown))}。"
            f" 可用组件: {', '.join(sorted(known))}"
        )

    # Rule 2: required components must be selected
    missing_required = sorted(
        name
        for name, comp in components.items()
        if comp.required and name not in selected_set
    )
    if missing_required:
        raise ComponentError(f"以下必选组件不可取消: {', '.join(missing_required)}")

    # Rule 3: dependency satisfaction
    for name in sorted(selected_set):
        comp = components[name]
        for dep in comp.dependencies:
            if dep not in selected_set:
                raise ComponentError(f"组件 '{name}' 依赖 '{dep}'，但 '{dep}' 未被选中")


# ---------------------------------------------------------------------------
# File enumeration
# ---------------------------------------------------------------------------


_EXCLUDED_DIRS = {
    "__pycache__",
    "node_modules",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".git",
    ".supermedicine",
    "workspaces",
}
_WHEEL_RESOURCES = Path("installer/resources")


def _excluded(relative: Path) -> bool:
    return (
        any(part.casefold() in _EXCLUDED_DIRS for part in relative.parts)
        or relative.name.startswith(".env")
        or relative.name.endswith(("~", ".log", ".tmp", ".token", ".pyc", ".pyo"))
    )


def _check_relative(entry: str) -> Path:
    path = Path(entry)
    if (
        not path.parts
        or PureWindowsPath(entry).anchor
        or ".." in path.parts
        or ":" in entry
        or "\\" in entry
        or _excluded(path)
    ):
        raise ComponentError(f"Unsafe component path: {entry!r}")
    return path


def checked_target(root: Path, relative: Path) -> Path:
    """Reject file/parent links (including Windows junctions) and hardlinks."""
    return _target_info(root.resolve(), relative)[0]


def _target_info(root: Path, relative: Path) -> tuple[Path, os.stat_result | None]:
    """Resolve every target against the *original* canonical installation root."""
    path = root / relative
    if relative.anchor or ".." in relative.parts or path.resolve() != path:
        raise ComponentError(f"Unsafe install path: {relative}")
    try:
        info = path.lstat()
    except FileNotFoundError:
        return path, None
    if stat.S_ISLNK(info.st_mode):
        raise ComponentError(f"Unsafe install path: {relative}")
    if stat.S_ISREG(info.st_mode) and info.st_nlink > 1:
        raise ComponentError(f"Shared install target: {relative}")
    return path, info


def manifest_for_root(root: Path) -> Path:
    packaged = root / _WHEEL_RESOURCES / "install.json"
    return packaged if packaged.is_file() else root / "install.json"


def _iter_source_files(
    source_root: Path,
    relative_entry: str,
    *,
    wheel: bool,
) -> list[tuple[Path, Path]]:
    """Expand a source, frozen payload or namespaced wheel entry."""
    relative = _check_relative(relative_entry)
    source = source_root / relative
    packaged = source_root / _WHEEL_RESOURCES
    if wheel and not relative_entry.endswith("/"):
        if relative_entry == "package-lock.json":
            source = source_root / "core/tui" / relative
        elif (packaged / relative).is_file():
            source = packaged / relative
    if source.resolve() != source:
        raise ComponentError(f"Linked component source: {relative}")
    if not relative_entry.endswith("/"):
        return [(source, relative)] if source.is_file() else []
    if not source.is_dir():
        return []

    pairs: list[tuple[Path, Path]] = []
    for current, directories, files in os.walk(source):
        folder = Path(current)
        directories[:] = [
            name
            for name in directories
            if not _excluded(Path(name))
            and (folder / name).resolve() == folder / name
            and not (wheel and folder / name == packaged)
        ]
        for filename in files:
            file = folder / filename
            rel = file.relative_to(source_root)
            if _excluded(rel) or file.is_symlink() or not file.is_file():
                continue
            if wheel and rel.as_posix() in (
                "core/tui/package.json",
                "core/tui/package-lock.json",
            ):
                continue
            pairs.append((file, rel))
    return pairs


def get_component_files(
    components: dict[str, ComponentDef],
    selected: list[str],
    source_root: str | os.PathLike[str] | None = None,
    *,
    strict: bool = False,
) -> list[tuple[Path, Path]]:
    """Return the ``(source, relative)`` file pairs for *selected* components.

    Parameters:
        components: Component definitions (from :func:`load_components`).
        selected: Names of components to include.
        source_root: Root directory that component ``files`` paths are
            relative to.  Defaults to the current working directory.

    Returns:
        A list of ``(source_absolute, relative)`` pairs, deduplicated and
        sorted by relative path.
    """

    root = Path(source_root).resolve() if source_root else Path.cwd()
    seen: dict[Path, Path] = {}
    wheel = (root / _WHEEL_RESOURCES / "install.json").is_file()
    scanned: set[str] = set()

    # A nested tree with its own component (e.g. core/web/) follows that
    # component's selection instead of leaking through the parent core/ tree.
    disabled = [
        _check_relative(entry)
        for name, component in components.items()
        if name not in selected
        for entry in component.files
        if entry.endswith("/")
    ]
    for name in selected:
        comp = components.get(name)
        if comp is None:
            logger.warning("未知组件 '%s'，跳过", name)
            continue
        for entry in comp.files:
            if entry in scanned:
                continue
            scanned.add(entry)
            pairs = _iter_source_files(root, entry, wheel=wheel)
            if strict and not pairs:
                raise ComponentError(f"Missing installation component: {entry}")
            for source, relative in pairs:
                if any(
                    relative.is_relative_to(path) and path != Path(entry)
                    for path in disabled
                ):
                    continue
                seen[relative] = source

    return sorted(((src, rel) for rel, src in seen.items()), key=lambda pair: pair[1])


# ---------------------------------------------------------------------------
# Installation (file copy)
# ---------------------------------------------------------------------------


def _same_payload(source: Path, target: Path, right: os.stat_result) -> bool:
    """Skip unchanged upgrades without trusting timestamps or caching file data."""
    left = source.stat()
    if left.st_size != right.st_size or left.st_mode != right.st_mode:
        return False
    with source.open("rb") as a, target.open("rb") as b:
        while True:
            block = a.read(256 * 1024)
            if block != b.read(256 * 1024):
                return False
            if not block:
                return True


def install_components(
    components: dict[str, ComponentDef],
    selected: list[str],
    install_path: str | os.PathLike[str],
    source_root: str | os.PathLike[str] | None = None,
    *,
    overwrite: bool = False,
    dry_run: bool = False,
    owned: set[str] | None = None,
    on_copied: Callable[[dict[str, Any]], None] | None = None,
) -> dict[str, Any]:
    """Copy files for *selected* components into *install_path*.

    Parameters:
        components: Component definitions (from :func:`load_components`).
        selected: Names of components to install.
        install_path: Destination directory.
        source_root: Root directory that component ``files`` paths are
            relative to.  Defaults to the current working directory.
        overwrite: When ``True``, overwrite existing files.
        dry_run: When ``True``, report what *would* happen without
            copying any files.

    Returns:
        A result dict with keys ``status``, ``target_dir``, ``file_count``,
        ``overwrite``, ``dry_run``, and optionally ``reason``.
    """

    validate_selection(components, selected)

    target_dir = Path(install_path).expanduser().resolve()
    files = get_component_files(components, selected, source_root, strict=True)

    result: dict[str, Any] = {
        "source_root": str(source_root) if source_root else str(Path.cwd()),
        "target_dir": str(target_dir),
        "components": sorted(selected),
        "file_count": len(files),
        "overwrite": overwrite,
        "dry_run": dry_run,
    }

    if not files:
        result.update({"status": "skipped", "reason": "no-files"})
        logger.info("组件安装跳过: 没有需要释放的文件")
        return result

    if target_dir == Path(source_root or Path.cwd()).resolve():
        # A checkout is usable as-is, but its source is never installer-owned.
        result.update({"status": "in-place", "file_count": 0, "payload_files": []})
        return result

    return copy_install_files(
        target_dir, files, result, overwrite=overwrite, dry_run=dry_run,
        owned=owned, on_copied=on_copied,
    )


def copy_install_files(
    target_dir: Path,
    files: list[tuple[Path, Path]],
    result: dict[str, Any],
    *,
    overwrite: bool,
    dry_run: bool,
    owned: set[str] | None,
    on_copied: Callable[[dict[str, Any]], None] | None,
) -> dict[str, Any]:
    """Use the same rollback boundary for staged releases and component installs."""
    selected = result.get("components", [])

    # There cannot be a conflict below an absent root. Still validate every
    # destination immediately before writing, including on a fresh install.
    existing: list[Path] = []
    if target_dir.exists():
        for _, relative in files:
            destination, info = _target_info(target_dir, relative)
            if info is None:
                continue
            if not stat.S_ISREG(info.st_mode):
                raise ComponentError(f"Target is not a regular file: {relative}")
            if owned is not None and relative.as_posix() not in owned:
                raise ComponentError(f"Unmanaged file already exists: {relative}")
            existing.append(destination)

    # Check for existing files when overwrite is False
    if not overwrite:
        if existing:
            result.update(
                {
                    "status": "skipped",
                    "reason": "target-exists",
                    "existing_count": len(existing),
                    "first_existing": str(existing[0]),
                }
            )
            logger.info(
                "组件安装跳过: 目标文件已存在 (%d 个冲突)，首个: %s",
                len(existing),
                existing[0],
            )
            return result

    if dry_run:
        result.update({"status": "dry-run", "reason": "would-copy"})
        logger.info(
            "组件安装 dry-run: target=%s files=%s components=%s",
            target_dir,
            len(files),
            sorted(selected),
        )
        return result

    # Keep backups on the destination filesystem instead of reading both
    # standalone executables into memory. A failed ownership-record write
    # must roll back the payload too, so the next attempt can safely retry.
    copied = 0
    target_dir.mkdir(parents=True, exist_ok=True)
    changes: list[tuple[Path, Path | None]] = []
    stage = Path(tempfile.mkdtemp(prefix=".sm-install-", dir=target_dir))
    retain_backups = False
    try:
        try:
            for source, relative in files:
                target, info = _target_info(target_dir, relative)
                if info is not None:
                    if not stat.S_ISREG(info.st_mode):
                        raise ComponentError(f"Target is not a regular file: {relative}")
                    if not overwrite or (owned is not None and relative.as_posix() not in owned):
                        raise ComponentError(f"Unmanaged file already exists: {relative}")
                    if _same_payload(source, target, info):
                        continue
                target.parent.mkdir(parents=True, exist_ok=True)
                temporary = stage / "next"
                shutil.copy2(source, temporary)
                backup = None
                if info is not None:
                    # An upgrade can spend seconds staging an EXE. Never
                    # claim a new or edited file as the old owned version.
                    _, current = _target_info(target_dir, relative)
                    if (current is None or not os.path.samestat(info, current)
                            or info.st_mtime_ns != current.st_mtime_ns
                            or info.st_size != current.st_size):
                        raise ComponentError(f"Target changed during install: {relative}")
                    backup = stage / "backup" / relative
                    backup.parent.mkdir(parents=True, exist_ok=True)
                    os.replace(target, backup)
                elif target.exists() or target.is_symlink():
                    raise ComponentError(f"Target appeared during install: {relative}")
                changes.append((target, backup))
                os.replace(temporary, target)
                copied += 1
            result["payload_files"] = [rel.as_posix() for _, rel in files]
            result["changed_count"] = copied
            result["unchanged_count"] = len(files) - copied
            result.update(
                {
                    "status": "copied",
                    "reason": "overwritten" if overwrite else "created",
                }
            )
            if on_copied is not None:
                on_copied(result)
        except BaseException:
            for target, backup in reversed(changes):
                try:
                    if backup is None:
                        target.unlink(missing_ok=True)
                    else:
                        os.replace(backup, target)
                except OSError:
                    # A locked destination must not lose the only old copy
                    # or prevent the remaining files from being restored.
                    retain_backups = True
                    logger.exception("回滚失败，备份目录保留在 %s", stage)
            logger.error(
                "组件安装失败: target=%s copied=%d/%d", target_dir, copied, len(files)
            )
            raise
    finally:
        if not retain_backups:
            shutil.rmtree(stage, ignore_errors=True)

    logger.info(
        "组件安装完成: target=%s files=%d components=%s",
        target_dir,
        copied,
        sorted(selected),
    )
    return result


def load_install_manifest(path: str | os.PathLike[str]) -> dict[str, Any]:
    """Read an installation manifest, returning an empty mapping if unavailable."""

    manifest_path = Path(path)
    if not manifest_path.is_file():
        return {}
    try:
        value = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return {}
    return value if isinstance(value, dict) else {}


@dataclass(frozen=True)
class InstallService:
    """Resolve and install manifest components without presentation logic."""

    manifest_path: Path
    source_root: Path
    components: dict[str, ComponentDef]

    @classmethod
    def from_manifest(
        cls,
        manifest_path: str | os.PathLike[str],
        *,
        source_root: str | os.PathLike[str] | None = None,
    ) -> InstallService:
        path = Path(manifest_path).expanduser().resolve()
        root = (Path(source_root) if source_root else path.parent).resolve()
        components = load_components(path)
        # EXEs are generated artifacts. Include them only in a staged Windows
        # release and never require them in a source checkout or Python wheel.
        if (root / "SuperMedicineGUI.exe").is_file() and (
            root / "dist/SuperMedicine.exe"
        ).is_file():
            for name, executable in (
                ("cli", "dist/SuperMedicine.exe"),
                ("gui", "SuperMedicineGUI.exe"),
            ):
                if name in components:
                    item = components[name]
                    components[name] = replace(item, files=(*item.files, executable))
        return cls(manifest_path=path, source_root=root, components=components)

    def default_selection(self) -> list[str]:
        return get_default_selection(self.components)

    def validate(self, selected: list[str]) -> None:
        validate_selection(self.components, selected)

    def diagnostics(self, selected: list[str]) -> dict[str, Any]:
        self.validate(selected)
        files = get_component_files(self.components, selected, self.source_root)
        return {
            "manifest": str(self.manifest_path),
            "source_root": str(self.source_root),
            "components": sorted(selected),
            "file_count": len(files),
            "missing_components": sorted(set(selected) - self.components.keys()),
        }

    def install(
        self,
        selected: list[str],
        install_path: str | os.PathLike[str],
        *,
        overwrite: bool = False,
        dry_run: bool = False,
        owned: set[str] | None = None,
        on_copied: Callable[[dict[str, Any]], None] | None = None,
    ) -> dict[str, Any]:
        return install_components(
            self.components,
            selected,
            install_path,
            self.source_root,
            overwrite=overwrite,
            dry_run=dry_run,
            owned=owned,
            on_copied=on_copied,
        )
