"""Shared PyInstaller build engine for preserved desktop executable targets."""

from __future__ import annotations

import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

DataItem = str | tuple[str, str]

# Standalone executables cannot rely on an adjacent installer payload. Keep
# the document allowlist in sync with install.json without bundling local notes.
FIGURE_REFERENCES = tuple(
    f"docs/references/figure/{name}.md"
    for name in (
        "chart_selection", "data_profiling", "journal_specs", "plot_recipes",
        "publication_checklist", "visual_review", "viz_pitfalls",
    )
)
APPLICATION_DATA_ITEMS = (
    "core", "permission", "plugins", "agents", "adapters", "assets",
    *FIGURE_REFERENCES,
)
APPLICATION_REQUIRED_FILES = (
    "core/web/frontend/index.html",
    "core/web/frontend/app.js",
    "core/web/frontend/style.css",
    "core/web/frontend/records.js",
    "core/web/frontend/reader.js",
    "core/web/frontend/appearance.js",
    "core/web/frontend/context.js",
    "core/web/frontend/reader.css",
    "core/web/frontend/context.css",
    "core/web/frontend/records.css",
    "core/web/frontend/record-templates.json",
    "permission/default_policy.yaml",
    "assets/logo.ico",
    *FIGURE_REFERENCES,
)


@dataclass(frozen=True)
class PyInstallerTarget:
    """Declarative inputs for one standalone executable."""

    entry_script: str
    output_name: str
    data_items: tuple[DataItem, ...]
    hidden_imports: tuple[str, ...]
    icon: Path
    build_extras: str | None = None
    required_modules: tuple[str, ...] = ()
    collect_submodules: tuple[str, ...] = ()
    windowed: bool = True
    include_version_info: bool = True
    required_files: tuple[str, ...] = ()


def _separator() -> str:
    return ";" if sys.platform == "win32" else ":"


def _add_data_args(root: Path, items: tuple[DataItem, ...]) -> list[str]:
    separator = _separator()
    args: list[str] = []
    for item in items:
        source_item, explicit_destination = (
            item if isinstance(item, tuple) else (item, None)
        )
        source = root / source_item
        if source.exists():
            destination = explicit_destination or (
                str(Path(source_item).parent) if source.is_file() else source_item
            )
            args.append(f"--add-data={source}{separator}{destination}")
        else:
            print(f"Warning: skipping missing data item: {source_item}")
    return args


def _write_version_info(root: Path, build_dir: Path, target: PyInstallerTarget) -> Path:
    project_text = (root / "pyproject.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', project_text, re.MULTILINE)
    version = match.group(1) if match else "0.0.0"
    numbers = [int(value) for value in re.findall(r"\d+", version)[:4]]
    version_tuple = tuple((numbers + [0, 0, 0, 0])[:4])
    version_file = build_dir / f"{target.output_name}-version.txt"
    build_dir.mkdir(parents=True, exist_ok=True)
    version_file.write_text(
        "VSVersionInfo(ffi=FixedFileInfo("
        f"filevers={version_tuple}, prodvers={version_tuple}, mask=0x3f, flags=0x0, "
        "OS=0x40004, fileType=0x1, subtype=0x0, date=(0, 0)), kids=["
        "StringFileInfo([StringTable('040904B0', ["
        f"StringStruct('FileDescription', '{target.output_name}'), "
        f"StringStruct('FileVersion', '{version}'), "
        "StringStruct('ProductName', 'SuperMedicine'), "
        f"StringStruct('ProductVersion', '{version}')])]), "
        "VarFileInfo([VarStruct('Translation', [1033, 1200])])])\n",
        encoding="utf-8",
    )
    return version_file


def build_executable(root: Path, target: PyInstallerTarget) -> Path | None:
    """Build *target* from *root* and return the produced executable if present."""

    entry = root / target.entry_script
    if not entry.is_file():
        print(f"Error: entry script not found: {entry}", file=sys.stderr)
        raise SystemExit(1)
    source_root = root.resolve()
    if ("node_modules", "node_modules") in target.data_items:
        from scripts.ci.check_opentui_dependencies import check_dependencies

        check_dependencies(source_root)
    for name in target.required_files:
        resource = source_root / name
        if not resource.is_file() or resource.resolve() != resource:
            raise SystemExit(f"Missing or redirected runtime resource: {name}")
    required_modules = ("PyInstaller", *target.required_modules)
    missing_modules = [
        module
        for module in required_modules
        if importlib.util.find_spec(module) is None
    ]
    if target.build_extras and missing_modules:
        print(f"Installing missing build modules: {', '.join(missing_modules)}")
        result = subprocess.run(
            [sys.executable, "-m", "pip", "install", target.build_extras], cwd=root
        )
        if result.returncode != 0:
            raise SystemExit(result.returncode)
    elif missing_modules:
        print(
            f"Error: missing build modules: {', '.join(missing_modules)}",
            file=sys.stderr,
        )
        raise SystemExit(1)

    dist = root / "dist"
    build_dir = root / "build"
    spec_file = root / f"{target.output_name}.spec"
    dist.mkdir(parents=True, exist_ok=True)
    if build_dir.exists():
        shutil.rmtree(build_dir)
    if spec_file.exists():
        spec_file.unlink()
    version_args: list[str] = []
    if target.include_version_info and sys.platform == "win32":
        version_file = _write_version_info(root, build_dir, target)
        version_args.append(f"--version-file={version_file}")

    command = [
        sys.executable,
        "-m",
        "PyInstaller",
        "--noconfirm",
        "--onefile",
        *(["--windowed"] if target.windowed else []),
        f"--name={target.output_name}",
        f"--distpath={dist}",
        f"--workpath={build_dir}",
        f"--specpath={root}",
        f"--icon={target.icon}",
        *version_args,
        *_add_data_args(root, target.data_items),
        *(f"--hidden-import={module}" for module in target.hidden_imports),
        *(f"--collect-submodules={module}" for module in target.collect_submodules),
        str(entry),
    ]
    print(f"Running PyInstaller to build {target.output_name}.exe ...")
    print(f"Command: {' '.join(command)}\n")
    result = subprocess.run(command, cwd=root)
    if result.returncode != 0:
        print(
            f"\nError: PyInstaller exited with code {result.returncode}",
            file=sys.stderr,
        )
        raise SystemExit(result.returncode)

    candidate = dist / f"{target.output_name}.exe"
    if not candidate.is_file():
        candidate = dist / target.output_name
    output: Path | None = candidate if candidate.is_file() else None
    if output is not None:
        size_mb = output.stat().st_size / (1024 * 1024)
        print(f"\nSuccessfully built: {output}  ({size_mb:.1f} MB)")
    else:
        print(f"\nWarning: expected output not found at {candidate}", file=sys.stderr)
    if build_dir.exists():
        shutil.rmtree(build_dir)
    if spec_file.exists():
        spec_file.unlink()
    return output


def build_application(root: Path) -> Path | None:
    """Build the standalone CLI application with all dynamic runtime resources."""

    root_text = str(root.resolve())
    if root_text not in sys.path:
        sys.path.insert(0, root_text)
    from cli.facade import _FORWARDED_COMMAND_GROUPS
    from scripts.ci.check_opentui_dependencies import NOTICE_FILES

    forwarded_modules = tuple(_FORWARDED_COMMAND_GROUPS)
    return build_executable(
        root,
        PyInstallerTarget(
            entry_script="cli_entry.py",
            output_name="SuperMedicine",
            data_items=(
                *APPLICATION_DATA_ITEMS, ("node_modules", "node_modules"),
                "package.json", "package-lock.json", "LICENSE", "THIRD_PARTY_NOTICES.md",
            ),
            required_files=(
                *APPLICATION_REQUIRED_FILES, *NOTICE_FILES,
                "package.json", "package-lock.json", "LICENSE", "THIRD_PARTY_NOTICES.md",
            ),
            hidden_imports=(
                "core",
                "core.web.server",
                "permission",
                "plugins",
                "agents",
                "adapters",
                *forwarded_modules,
            ),
            icon=root / "assets" / "logo.ico",
            build_extras=".[web]",
            required_modules=("fastapi", "uvicorn", "websockets"),
            collect_submodules=("fastapi", "uvicorn", "websockets"),
            windowed=False,
        ),
    )


def verify_application_executable(output: Path) -> None:
    """Exercise the packaged bridge plus OpenTUI mouse and Enter paths."""

    with tempfile.TemporaryDirectory(prefix="supermedicine-opentui-self-test-") as temp:
        test_root = Path(temp)
        environment = dict(os.environ)
        environment["SM_CONFIG"] = str(test_root / "config.yaml")
        bridge_result = subprocess.run(
            [str(output), "--bridge-self-test"],
            cwd=test_root,
            env=environment,
            text=True,
            encoding="utf-8",
            errors="replace",
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=45,
        )
        interaction_result = subprocess.run(
            [str(output), "--opentui-self-test"],
            cwd=test_root,
            env=environment,
            text=True,
            encoding="utf-8",
            errors="replace",
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=45,
        )
    try:
        bridge_report = json.loads(bridge_result.stdout)
    except json.JSONDecodeError:
        bridge_report = {}
    if (
        bridge_result.returncode
        or bridge_result.stderr.strip()
        or bridge_report.get("ok") is not True
    ):
        raise SystemExit(
            "Packaged bridge self-test failed "
            f"(exit={bridge_result.returncode}):\n"
            f"{bridge_result.stdout}{bridge_result.stderr}"
        )
    expected = (
        "SUPERMEDICINE_OPENTUI_NAV_OK",
        "SUPERMEDICINE_OPENTUI_FULL_PAGE_OK",
    )
    combined = interaction_result.stdout + interaction_result.stderr
    if (
        interaction_result.returncode
        or interaction_result.stderr.strip()
        or not all(signal in combined for signal in expected)
    ):
        raise SystemExit(
            "Packaged OpenTUI interaction self-test failed "
            f"(exit={interaction_result.returncode}):\n{combined}"
        )


if __name__ == "__main__":
    if sys.argv[1:] != ["application"]:
        raise SystemExit("usage: _pyinstaller_builder.py application")
    application = build_application(Path.cwd())
    if application is None:
        raise SystemExit("Application build did not produce SuperMedicine.exe")
    verify_application_executable(application)
