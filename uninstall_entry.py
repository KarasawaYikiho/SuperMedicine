#!/usr/bin/env python3
"""SuperMedicine safe local uninstaller.

By default the uninstaller keeps workspaces, local state and recorded user
data. Removal is limited to recorded installation artifacts and explicit
targets within the project. Purging data requires a separate opt-in and
confirmation. Never follow links to remove the files they point to.
"""

from __future__ import annotations

import argparse
import json
import logging
import os
import shutil
import subprocess
import sys
from tempfile import NamedTemporaryFile
from collections.abc import Iterable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from core.logs.formatting import configure_console
from installer.component_installer import load_install_manifest
from permission.redaction import redact_sensitive

logger = logging.getLogger(__name__)

PROJECT_MARKER = "supermedicine"
INSTALL_RECORD = ".supermedicine/install-record.json"
INSTALL_MANIFEST = "install.json"
FILE_ONLY_KEYS = ("payload_files", "binaries", "binary_paths", "shortcuts", "shortcut_paths")
PURGE_MARKER = "purge supermedicine"
# Protect legacy installations too, even with missing or incomplete records.
USER_DATA_ROOTS = (".supermedicine", "workspaces")
INSTALL_RECORD_PATH_KEYS: tuple[str, ...] = (
    "created_paths",
    "payload_files",
    "platform_target_paths",
    "installer_created_platform_target_paths",
    "binaries",
    "binary_paths",
    "shortcuts",
    "shortcut_paths",
    "config_dirs",
    "configuration_dirs",
    "cache_dirs",
    "log_dirs",
    "logs",
    "temp_dirs",
    "temporary_dirs",
)
USER_DATA_PATH_KEYS: tuple[str, ...] = (
    "user_data_paths",
    "preserve_paths",
    "data_dirs",
)
SENSITIVE_KEY_PARTS = (
    "api_key",
    "apikey",
    "token",
    "secret",
    "password",
    "authorization",
)


@dataclass(frozen=True)
class RemovalCandidate:
    path: Path
    reason: str
    recorded: bool = False
    user_data: bool = False


@dataclass(frozen=True)
class Residual:
    kind: str
    target: str
    reason: str
    suggestion: str


def _redact_text(value: str) -> str:
    return str(redact_sensitive(value))


def _redact_data(data: Any) -> Any:
    if isinstance(data, dict):
        result: dict[str, Any] = {}
        for key, value in data.items():
            if any(
                part in str(key).lower().replace("-", "_")
                for part in SENSITIVE_KEY_PARTS
            ):
                result[key] = "<redacted>" if value else value
            else:
                result[key] = _redact_data(value)
        return result
    if isinstance(data, list):
        return [_redact_data(item) for item in data]
    if isinstance(data, str):
        return _redact_text(data)
    return data


def _safe_display(path: Path, project_dir: Path) -> str:
    try:
        return path.resolve().relative_to(project_dir.resolve()).as_posix()
    except ValueError:
        return "<outside-project>"


def _load_install_record(project_dir: Path) -> dict[str, Any]:
    record_path = project_dir / INSTALL_RECORD
    if record_path.resolve() != record_path or not record_path.is_file():
        return {}
    try:
        loaded = json.loads(record_path.read_text(encoding="utf-8"))
    except (json.JSONDecodeError, UnicodeDecodeError):
        logger.warning(
            "Ignoring invalid install record: %s",
            _safe_display(record_path, project_dir),
        )
        return {}
    if not isinstance(loaded, dict):
        return {}
    if (loaded.get("name", PROJECT_MARKER) != PROJECT_MARKER
            or loaded.get("install_dir", str(project_dir)) != str(project_dir)):
        logger.warning("Ignoring an install record for a different installation")
        # Preserve custom user data declarations, but grant no deletion rights.
        preserved = list(_iter_user_data_paths(loaded))
        if isinstance(loaded.get("artifacts"), dict):
            preserved.extend(_iter_user_data_paths(loaded["artifacts"]))
        return {"artifacts": {"user_data_paths": preserved}}
    return loaded


def _load_install_manifest(project_dir: Path) -> dict[str, Any]:
    manifest_path = project_dir / INSTALL_MANIFEST
    if manifest_path.resolve() != manifest_path:
        return {}
    loaded = load_install_manifest(project_dir / INSTALL_MANIFEST)
    if manifest_path.is_file() and not loaded:
        logger.warning(
            "Ignoring invalid install manifest: %s",
            _safe_display(manifest_path, project_dir),
        )
    return loaded


def _iter_component_file_paths(
    component_defs: dict[str, dict[str, Any]],
    component_names: Iterable[str],
) -> Iterable[str]:
    """Yield component selectors, never inferred ownership of an entire tree."""
    for name in component_names:
        comp = component_defs.get(name)
        if not isinstance(comp, dict):
            logger.warning("Unknown component '%s' in definitions, skipping", name)
            continue
        raw_files = comp.get("files", [])
        if not isinstance(raw_files, list):
            continue
        for entry in raw_files:
            if not isinstance(entry, str) or not entry.strip():
                continue
            yield entry
        # These files are added dynamically when the staged payload includes
        # both Windows binaries. The inventory still has to own each file.
        if name == "gui":
            yield "SuperMedicineGUI.exe"
        elif name == "cli":
            yield "dist/SuperMedicine.exe"


def _iter_string_values(value: Any) -> Iterable[str]:
    if isinstance(value, str) and value.strip():
        yield value
    elif isinstance(value, list):
        for item in value:
            yield from _iter_string_values(item)
    elif isinstance(value, dict):
        path_value = value.get("path") or value.get("target") or value.get("location")
        if isinstance(path_value, str) and path_value.strip():
            yield path_value


def _iter_recorded_paths(
    record: dict[str, Any], keys: Iterable[str] = INSTALL_RECORD_PATH_KEYS
) -> Iterable[str]:
    key_tuple = tuple(keys)
    for key in key_tuple:
        values = record.get(key, [])
        yield from _iter_string_values(values)
    platforms = record.get("platforms", {})
    if isinstance(platforms, dict):
        for platform in platforms.values():
            if isinstance(platform, dict):
                platform_keys = (
                    (*key_tuple, "target_paths")
                    if "platform_target_paths" in key_tuple
                    else key_tuple
                )
                for key in platform_keys:
                    yield from _iter_string_values(platform.get(key, []))


def _iter_user_data_paths(record: dict[str, Any]) -> Iterable[str]:
    yield from _iter_recorded_paths(record, USER_DATA_PATH_KEYS)


def _iter_recorded_names(record: dict[str, Any], key: str) -> Iterable[str]:
    yield from _iter_string_values(record.get(key, []))
    platforms = record.get("platforms", {})
    if isinstance(platforms, dict):
        for platform in platforms.values():
            if isinstance(platform, dict):
                yield from _iter_string_values(platform.get(key, []))


def _resolve_candidate(project_dir: Path, path_value: str) -> Path:
    candidate = Path(os.path.expanduser(os.path.expandvars(path_value)))
    if not candidate.is_absolute():
        candidate = project_dir / candidate
    return candidate


def _payload_paths(
    project_dir: Path,
    record: dict[str, Any],
    manifest: dict[str, Any],
    components: Iterable[str] | None,
    skipped: list[str],
) -> Iterable[str]:
    """Component directories are selectors, not recursive deletion rights."""
    inventory = _iter_recorded_paths(record, ("payload_files",))
    if components is None:
        yield from inventory
        return
    installed = record.get("installed_components")
    definitions = manifest.get("components")
    if (
        not isinstance(installed, list) or not isinstance(definitions, dict)
        or any(not isinstance(name, str) or not isinstance(definitions.get(name), dict) for name in installed)
    ):
        skipped.append("missing-component-inventory")
        return
    requested = []
    for name in components:
        if name in installed:
            requested.append(name)
        else:
            skipped.append(f"component-not-installed:{name}")
    remaining = [name for name in installed if name not in requested]
    for name in remaining:
        dependencies = definitions[name].get("dependencies", [])
        if not isinstance(dependencies, list) or any(dep in requested for dep in dependencies):
            skipped.append(f"component-required-by:{name}")
            return
    if not requested:
        return
    selectors = [
        _resolve_candidate(project_dir, entry)
        for entry in _iter_component_file_paths(definitions, requested)
    ]
    other_selectors = [
        _resolve_candidate(project_dir, entry)
        for entry in _iter_component_file_paths(definitions, remaining)
    ]
    for raw_path in inventory:
        path = _resolve_candidate(project_dir, raw_path)
        # This selector is shared by every installed component, even when
        # only the first one explicitly lists it in the manifest.
        if path == project_dir / INSTALL_MANIFEST:
            if not remaining:
                yield raw_path
            continue
        if any(
            path.is_relative_to(selector)
            and not any(folder.is_relative_to(selector) and path.is_relative_to(folder) for folder in other_selectors)
            for selector in selectors
        ):
            yield raw_path


def _recorded_bytecode(paths: Iterable[Path]) -> Iterable[RemovalCandidate]:
    """Only remove bytecode matching inventoried modules, not unrelated caches."""
    modules: dict[Path, set[str]] = {}
    for path in paths:
        if path.suffix == ".py":
            modules.setdefault(path.parent / "__pycache__", set()).add(path.stem)
    for cache, stems in modules.items():
        if cache.resolve() != cache or not cache.is_dir():
            continue
        for item in sorted(cache.glob("*.pyc")):
            if item.name.partition(".")[0] in stems and item.is_file():
                yield RemovalCandidate(item, "recorded-installer-cache", recorded=True)


def collect_removal_candidates(
    project_dir: Path,
    explicit_targets: Iterable[str] = (),
    *,
    preserve_user_data: bool = True,
    components: Iterable[str] | None = None,
) -> tuple[list[RemovalCandidate], list[str]]:
    project_dir = project_dir.resolve()
    if not isinstance(preserve_user_data, bool):
        raise TypeError("preserve_user_data must be an explicit boolean")
    if components is not None and not preserve_user_data:
        raise ValueError("Cannot purge user data during component-only removal")
    record = _load_install_record(project_dir)
    manifest = _load_install_manifest(project_dir)
    uninstall_manifest = manifest.get("uninstall")
    if not isinstance(uninstall_manifest, dict):
        uninstall_manifest = {}
    candidates: list[RemovalCandidate] = []
    skipped: list[str] = []

    # Discover *all* protected roots before considering any removal. An old
    # record may list the same tree under both created_paths and user_data_paths.
    protected: set[Path] = set()
    # A generic directory named "workspaces" alone does not establish ownership.
    if (
        not (project_dir / ".supermedicine").is_dir()
        and manifest.get("name") != PROJECT_MARKER
    ):
        protected.add(project_dir / "workspaces")
    # Some older update records keep previous protections only under artifacts.
    # A stale inventory can extend protection, but never grant deletion rights.
    previous = record.get("artifacts")
    previous_data = (
        _iter_user_data_paths(previous)
        if preserve_user_data and isinstance(previous, dict)
        else ()
    )
    for raw_path in dict.fromkeys(
        (
            *USER_DATA_ROOTS,
            *previous_data,
            *_iter_user_data_paths(record),
            *_iter_user_data_paths(uninstall_manifest),
        )
    ):
        data_path = _resolve_candidate(project_dir, raw_path)
        if preserve_user_data:
            # Protect both the link and its destination from a recursive parent.
            for root in (Path(os.path.abspath(data_path)), data_path.resolve()):
                if root.is_relative_to(project_dir):
                    protected.add(root)
            skipped.append(f"preserved-user-data:{data_path}")
        else:
            candidates.append(RemovalCandidate(data_path, "user-data", user_data=True))

    if components is None:
        artifact_keys = tuple(
            key for key in INSTALL_RECORD_PATH_KEYS if key not in FILE_ONLY_KEYS
        )
        for source, keys, reason in (
            (record, artifact_keys, "recorded-installer-created"),
            (
                uninstall_manifest,
                artifact_keys,
                "manifest-uninstall-artifact",
            ),
        ):
            for raw_path in _iter_recorded_paths(source, keys):
                candidates.append(
                    RemovalCandidate(
                        _resolve_candidate(project_dir, raw_path), reason, recorded=True
                    )
                )

    file_inventory = list(_payload_paths(project_dir, record, manifest, components, skipped))
    if components is None:
        file_inventory.extend(_iter_recorded_paths(record, FILE_ONLY_KEYS[1:]))
        file_inventory.extend(_iter_recorded_paths(uninstall_manifest, FILE_ONLY_KEYS))
    for raw_path in file_inventory:
        path = _resolve_candidate(project_dir, raw_path)
        if path.is_dir():
            skipped.append(f"payload-not-file:{path}")
            continue
        candidates.append(
            RemovalCandidate(path, "recorded-payload-file", recorded=True)
        )

    for raw_path in explicit_targets:
        candidates.append(
            RemovalCandidate(
                _resolve_candidate(project_dir, raw_path),
                "explicit-installer-created-target",
                recorded=True,
            )
        )

    unique: dict[Path, RemovalCandidate] = {}

    def consider(candidate: RemovalCandidate) -> None:
        resolved = candidate.path.resolve()
        lexical = Path(os.path.abspath(candidate.path))
        if lexical.is_relative_to(project_dir) and resolved != lexical:
            skipped.append(f"linked-path:{lexical}")
            return
        if not resolved.is_relative_to(project_dir):
            skipped.append(f"outside-project:{resolved}")
            return
        if resolved == project_dir:
            skipped.append("project-root-not-removed")
            return
        if resolved != Path(os.path.abspath(candidate.path)):
            skipped.append(f"linked-path:{candidate.path}")
            return
        if any(
            resolved.is_relative_to(root) or root.is_relative_to(resolved)
            for root in protected
        ):
            skipped.append(f"preserved-user-data-overlap:{resolved}")
            return
        if resolved not in unique or candidate.user_data:
            unique[resolved] = RemovalCandidate(
                resolved, candidate.reason, candidate.recorded, candidate.user_data
            )

    for candidate in candidates:
        consider(candidate)
    for cache in _recorded_bytecode(
        [item.path for item in unique.values() if item.recorded]
    ):
        consider(cache)
    return sorted(
        unique.values(), key=lambda item: len(item.path.parts), reverse=True
    ), skipped


def _delete_path(path: Path) -> None:
    if path.is_dir() and not path.is_symlink():
        shutil.rmtree(path)
    elif path.exists() or path.is_symlink():
        path.unlink()


def _prune_empty_parent_directories(path: Path, project_dir: Path) -> None:
    """Remove only empty parents of an owned file, never the install root."""
    current = path.parent
    while current != project_dir and current.is_relative_to(project_dir):
        if current.resolve() != current:
            break
        try:
            current.rmdir()
        except OSError:
            break
        current = current.parent


def _repair_suggestion(kind: str, target: str) -> str:
    suggestions = {
        "path": f"Remove '{target}' from PATH manually or rerun uninstall with sufficient permissions.",
        "environment": f"Unset environment variable '{target}' manually from the user/system environment.",
        "service": f"Stop and delete service '{target}' manually with service manager permissions.",
        "registry": f"Remove registry key/value '{target}' manually after confirming it belongs to SuperMedicine.",
        "file": f"Delete '{target}' manually after closing programs that may be using it.",
    }
    return suggestions.get(
        kind, f"Review and remove '{target}' manually if it belongs to SuperMedicine."
    )


def _residual(kind: str, target: str, reason: str) -> Residual:
    return Residual(
        kind=kind,
        target=target,
        reason=reason,
        suggestion=_repair_suggestion(kind, target),
    )


def _remove_path_from_env_value(
    path_value: str, entries: Iterable[str]
) -> tuple[str, list[str]]:
    wanted = {
        os.path.normcase(
            os.path.normpath(os.path.expanduser(os.path.expandvars(entry)))
        )
        for entry in entries
        if entry
    }
    kept: list[str] = []
    removed: list[str] = []
    for item in path_value.split(os.pathsep):
        normalized = os.path.normcase(
            os.path.normpath(os.path.expanduser(os.path.expandvars(item)))
        )
        if normalized in wanted:
            removed.append(item)
        else:
            kept.append(item)
    return os.pathsep.join(kept), removed


def _cleanup_process_environment(
    record: dict[str, Any], *, dry_run: bool
) -> tuple[list[str], list[Residual]]:
    cleaned: list[str] = []
    residuals: list[Residual] = []
    path_entries = list(_iter_recorded_names(record, "path_entries"))
    if path_entries:
        current_path = os.environ.get("PATH", "")
        new_path, removed = _remove_path_from_env_value(current_path, path_entries)
        if removed:
            cleaned.extend(f"PATH:{entry}" for entry in removed)
            if not dry_run:
                os.environ["PATH"] = new_path

    for name in _iter_recorded_names(record, "environment_variables"):
        if name in os.environ:
            cleaned.append(f"env:{name}")
            if not dry_run:
                os.environ.pop(name, None)
    return cleaned, residuals


def _cleanup_windows_registry_environment(
    record: dict[str, Any], *, dry_run: bool
) -> tuple[list[str], list[Residual]]:
    if sys.platform != "win32":
        return [], []
    env_vars = list(_iter_recorded_names(record, "environment_variables"))
    path_entries = list(_iter_recorded_names(record, "path_entries"))
    if not env_vars and not path_entries:
        return [], []
    try:
        import winreg  # type: ignore[import-not-found]
    except ImportError:
        return [], []
    cleaned: list[str] = []
    residuals: list[Residual] = []
    hives = [
        (winreg.HKEY_CURRENT_USER, r"Environment"),
        (
            winreg.HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        ),
    ]
    for hive, subkey in hives:
        try:
            access = winreg.KEY_READ | (winreg.KEY_SET_VALUE if not dry_run else 0)
            with winreg.OpenKey(hive, subkey, 0, access) as key:
                if path_entries:
                    try:
                        path_value, value_type = winreg.QueryValueEx(key, "Path")
                    except OSError:
                        path_value = ""
                        value_type = winreg.REG_EXPAND_SZ
                    if isinstance(path_value, str):
                        new_path, removed = _remove_path_from_env_value(
                            path_value, path_entries
                        )
                        if removed:
                            cleaned.extend(
                                f"registry-path:{entry}" for entry in removed
                            )
                            if not dry_run:
                                winreg.SetValueEx(key, "Path", 0, value_type, new_path)
                for name in env_vars:
                    try:
                        winreg.QueryValueEx(key, name)
                    except OSError:
                        continue
                    cleaned.append(f"registry-env:{name}")
                    if not dry_run:
                        winreg.DeleteValue(key, name)
        except PermissionError as exc:
            residuals.append(_residual("registry", subkey, f"Permission denied: {exc}"))
        except OSError as exc:
            residuals.append(_residual("registry", subkey, str(exc)))
    return cleaned, residuals


def _cleanup_windows_services(
    record: dict[str, Any], *, dry_run: bool
) -> tuple[list[str], list[Residual]]:
    if sys.platform != "win32":
        return [], []
    cleaned: list[str] = []
    residuals: list[Residual] = []
    for service_name in _iter_recorded_names(record, "services"):
        cleaned.append(f"service:{service_name}")
        if dry_run:
            continue
        for command in (("sc", "stop", service_name), ("sc", "delete", service_name)):
            completed = subprocess.run(
                command, capture_output=True, text=True, check=False
            )
            combined = f"{completed.stdout}\n{completed.stderr}"
            if (
                completed.returncode != 0
                and "does not exist" not in combined.lower()
                and "1060" not in combined
            ):
                residuals.append(
                    _residual(
                        "service",
                        service_name,
                        combined.strip() or f"command failed: {' '.join(command)}",
                    )
                )
                break
    return cleaned, residuals


def _cleanup_registry_keys(
    record: dict[str, Any], *, dry_run: bool
) -> tuple[list[str], list[Residual]]:
    cleaned: list[str] = []
    residuals: list[Residual] = []
    for registry_key in _iter_recorded_names(record, "registry_keys"):
        residuals.append(
            _residual(
                "registry",
                registry_key,
                "Automatic registry key deletion is not performed unless recorded as environment cleanup",
            )
        )
        if dry_run:
            cleaned.append(f"registry-planned:{registry_key}")
    return cleaned, residuals


def _retire_payload_paths(
    project: Path, removed: list[str], completed: tuple[str, ...] | None,
) -> None:
    """Do not reclaim a user's replacement files on a later uninstall/update."""
    record = _load_install_record(project)
    if record.get("name") != PROJECT_MARKER:
        return
    removed_paths = {project / name for name in removed}
    changed = False
    for source in (record, record.get("artifacts")):
        if not isinstance(source, dict):
            continue
        for key in FILE_ONLY_KEYS:
            prior = source.get(key)
            if not isinstance(prior, list):
                continue
            remaining = [
                p for p in prior
                if not isinstance(p, str) or _resolve_candidate(project, p) not in removed_paths
            ]
            if remaining != prior:
                source[key] = remaining
                changed = True
        installed = source.get("installed_components")
        if isinstance(installed, list) and (completed is None or completed):
            retained = [name for name in installed if completed is not None and name not in completed]
            if retained == installed:
                continue
            source["installed_components"] = retained
            changed = True
    if changed:
        # The installed Python modules may already have been removed.
        path = project / INSTALL_RECORD
        temporary = NamedTemporaryFile("w", encoding="utf-8", dir=path.parent, delete=False)
        try:
            with temporary:
                json.dump(record, temporary, ensure_ascii=False, indent=2, sort_keys=True)
                temporary.write("\n")
            os.replace(temporary.name, path)
        finally:
            Path(temporary.name).unlink(missing_ok=True)


def uninstall(
    project_dir: Path,
    *,
    dry_run: bool = False,
    force: bool = False,
    yes: bool = False,
    explicit_targets: Iterable[str] = (),
    preserve_user_data: bool = True,
    components: Iterable[str] | None = None,
) -> dict[str, Any]:
    if not all(type(flag) is bool for flag in (dry_run, force, yes, preserve_user_data)):
        raise TypeError("Uninstall flags must be explicit booleans")
    project_dir = project_dir.resolve()
    logger.info(
        "Uninstall stage=collect project_dir=%s dry_run=%s force=%s preserve_user_data=%s",
        project_dir,
        dry_run,
        force,
        preserve_user_data,
    )
    # A component-only removal must not change global PATH, services or registry.
    selected = None if components is None else tuple(components)
    record = _load_install_record(project_dir) if selected is None else {}
    candidates, skipped = collect_removal_candidates(
        project_dir,
        explicit_targets,
        preserve_user_data=preserve_user_data,
        components=selected,
    )
    if selected == ():
        skipped.append("empty-component-selection")
    blockers = [s for s in skipped if s.startswith((
        "component-required-by:", "missing-component-inventory",
        "empty-component-selection", "component-not-installed:",
    ))]
    if blockers:
        logger.error("Cannot uninstall components: %s", ", ".join(blockers))
        return {"status": "blocked", "planned": [], "removed": [], "skipped": skipped}
    existing = []
    missing: list[str] = []
    for candidate in candidates:
        if candidate.path.exists() or candidate.path.is_symlink():
            existing.append(candidate)
        elif candidate.recorded:
            missing.append(candidate.path.relative_to(project_dir).as_posix())
    # Component removal relies on the manifest to select inventoried files.
    # Keep it until the end in case an executable is still open on Windows.
    manifest_path = project_dir / INSTALL_MANIFEST
    existing.sort(key=lambda item: item.path == manifest_path)

    if not dry_run and not yes and not (force and preserve_user_data):
        marker = PROJECT_MARKER if preserve_user_data else PURGE_MARKER
        scope = (
            "installed files only (keeping user data)"
            if preserve_user_data
            else "installed files AND all workspaces, local state and recorded user data"
        )
        confirmation = ""
        if not force:
            try:
                confirmation = (
                    input(f"Type '{marker}' to remove {scope} under {project_dir}: ")
                    .strip()
                    .lower()
                )
            except (EOFError, KeyboardInterrupt, OSError):
                pass  # Closed stdin, interruption and failed prompts cancel safely.
        if confirmation != marker:
            if force:
                logger.warning(
                    "Purging data requires --yes; --force is not sufficient."
                )
            cancelled_result: dict[str, Any] = {
                "status": "cancelled",
                "planned": [],
                "removed": [],
                "skipped": skipped + ["confirmation-mismatch"],
            }
            logger.info(
                json.dumps(_redact_data(cancelled_result), ensure_ascii=False, indent=2)
            )
            return cancelled_result

    removed: list[str] = []
    residuals: list[Residual] = []
    for reason in skipped:
        if reason.startswith(("payload-not-file:", "linked-path:")):
            residuals.append(Residual(
                "file", reason.split(":", 1)[1], "Installation path was replaced",
                "Check the installation entry and preserve unrelated files before retrying.",
            ))
    planned: list[dict[str, str]] = []
    prunable: dict[Path, Path] = {}
    for candidate in existing:
        # The plan already holds canonical paths; check again before deletion.
        relative = candidate.path.relative_to(project_dir).as_posix()
        planned.append({"path": relative, "reason": candidate.reason})
        if not dry_run:
            if candidate.path == manifest_path and residuals:
                skipped.append("manifest-retained-for-retry")
                continue
            try:
                logger.info(
                    "Uninstall stage=remove path=%s reason=%s",
                    relative,
                    candidate.reason,
                )
                if candidate.path.resolve() != candidate.path or (
                    candidate.reason
                    in {"recorded-payload-file", "recorded-installer-cache"}
                    and candidate.path.is_dir()
                ):
                    raise OSError("Path changed since the removal plan was built")
                _delete_path(candidate.path)
                prunable[candidate.path.parent] = candidate.path
                removed.append(relative)
            except OSError as exc:
                logger.error(
                    "Uninstall stage=remove-failed path=%s error=%s",
                    relative,
                    redact_sensitive(str(exc)),
                )
                residuals.append(_residual("file", relative, str(exc)))

    for path in prunable.values():
        _prune_empty_parent_directories(path, project_dir)
    if preserve_user_data and not dry_run:
        try:
            incomplete = residuals or any(
                s.startswith(("payload-not-file:", "linked-path:", "outside-project:"))
                for s in skipped
            )
            _retire_payload_paths(project_dir, removed + missing, () if incomplete else selected)
        except OSError as exc:
            residuals.append(_residual("file", INSTALL_RECORD, str(exc)))

    environment_cleaned, environment_residuals = _cleanup_process_environment(
        record, dry_run=dry_run
    )
    registry_environment_cleaned, registry_environment_residuals = (
        _cleanup_windows_registry_environment(record, dry_run=dry_run)
    )
    service_cleaned, service_residuals = _cleanup_windows_services(
        record, dry_run=dry_run
    )
    registry_cleaned, registry_residuals = _cleanup_registry_keys(
        record, dry_run=dry_run
    )
    residuals.extend(environment_residuals)
    residuals.extend(registry_environment_residuals)
    residuals.extend(service_residuals)
    residuals.extend(registry_residuals)

    result: dict[str, Any] = {
        "status": "dry-run"
        if dry_run
        else ("removed-with-residuals" if residuals else "removed"),
        "project_dir": _safe_display(project_dir, project_dir),
        "ownership_rule": "Only installer artifacts and explicit in-project targets; workspaces, local state and recorded user data are protected unless purge is explicitly requested and confirmed.",
        "preserve_user_data": preserve_user_data,
        "planned": planned,
        "removed": removed,
        "environment_cleaned": environment_cleaned + registry_environment_cleaned,
        "services_cleaned": service_cleaned,
        "registry_cleaned": registry_cleaned,
        "residuals": [residual.__dict__ for residual in residuals],
        "repair_suggestions": [residual.suggestion for residual in residuals],
        "skipped": skipped,
    }
    logger.info(json.dumps(_redact_data(result), ensure_ascii=False, indent=2), extra={"data_output": True})
    return result


def main() -> int:
    configure_console()
    parser = argparse.ArgumentParser(
        description="Safely remove SuperMedicine-owned local install artifacts",
        allow_abbrev=False,
    )
    parser.add_argument(
        "--project-dir",
        type=Path,
        default=Path.cwd(),
        help="Project directory to clean; defaults to cwd",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Show what would be removed without deleting anything",
    )
    parser.add_argument(
        "--yes",
        action="store_true",
        help="Confirm interactive uninstall without typing the marker",
    )
    parser.add_argument(
        "--force",
        action="store_true",
        help="Non-interactive normal uninstall; never confirms data purge",
    )
    parser.add_argument(
        "--target",
        action="append",
        default=[],
        help="Additional installer-created target path to remove if inside project",
    )
    data_policy = parser.add_mutually_exclusive_group()
    data_policy.add_argument(
        "--preserve-user-data",
        action="store_true",
        help="Keep workspaces, local state and recorded user data (default)",
    )
    data_policy.add_argument(
        "--purge-user-data",
        "--remove-user-data",
        action="store_true",
        help="Delete workspaces, local state and recorded user data; requires typing the purge marker or --yes",
    )
    parser.add_argument(
        "--components",
        type=str,
        default=None,
        help=(
            "Comma-separated list of component names to uninstall "
            "(default: all installed components from install-record.json). "
            "Only effective when install-record.json contains an 'installed_components' field."
        ),
    )
    args = parser.parse_args()
    component_list: list[str] | None = None
    if args.components is not None:
        if args.purge_user_data:
            parser.error("--components cannot be combined with --purge-user-data")
        component_list = [c.strip() for c in args.components.split(",") if c.strip()]
    result = uninstall(
        args.project_dir,
        dry_run=args.dry_run,
        force=args.force,
        yes=args.yes,
        explicit_targets=args.target,
        preserve_user_data=not args.purge_user_data,
        components=component_list,
    )
    return 0 if result["status"] in {"dry-run", "removed"} else 1


if __name__ == "__main__":
    raise SystemExit(main())
