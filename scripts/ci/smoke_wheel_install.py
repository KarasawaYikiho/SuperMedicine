"""Exercise an installed wheel from outside the checkout and without site-packages."""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path


def check_resources(target: Path) -> list[str]:
    from core.plugin_registry import PluginRegistry

    required_files = (
        "cli_entry.py",
        "gui_entry.py",
        "install.py",
        "install_entry.py",
        "uninstall_entry.py",
        "desktop/__main__.py",
        "installer/resources/install.json",
        "installer/resources/THIRD_PARTY_NOTICES.md",
        "installer/resources/README.zh-CN.md",
        "installer/resources/feature_manifest.json",
        "installer/resources/docs/guides/INSTALL.md",
        "installer/resources/docs/guides/WEB.md",
        "plugins/rag/ranking.py",
        "plugins/tools/heatmap/runner.py",
        "plugins/tools/r_umap/runner.R",
        "permission/default_policy.yaml",
        "core/web/frontend/index.html",
        "core/web/frontend/app.js",
        "core/web/frontend/style.css",
        "core/web/frontend/records.js",
        "core/web/frontend/reader.js",
        "core/conversation.py",
        "core/logs/formatting.py",
        "core/web/conversation.py",
        "core/web/appearance.py",
        "core/web/reader_stream.py",
        "core/llm_output.py",
        "core/web/frontend/appearance.js",
        "core/web/frontend/context.js",
        "core/web/frontend/reader.css",
        "core/web/frontend/context.css",
        "core/web/frontend/records.css",
        "core/web/frontend/record-templates.json",
        "core/tui/opentui_runtime.mjs",
        "core/tui/opentui/main.ts",
        "core/tui/opentui/activity.ts",
        "core/tui/package.json",
        "core/tui/package-lock.json",
        "core/tui/LICENSE",
        "core/tui/notices/opentui/LICENSE-FFMPEG",
        "core/tui/notices/opentui/FFMPEG-SOURCE.md",
    )
    missing = [name for name in required_files if not (target / name).is_file()]
    if missing:
        raise SystemExit(f"wheel is missing resources: {missing}")
    plugin_root = target / "plugins"
    manifests = set(plugin_root.rglob("plugin.yaml"))
    manifests.update(
        path
        for path in plugin_root.rglob("tool.yaml")
        if not path.with_name("plugin.yaml").is_file()
    )
    registry = PluginRegistry(plugin_root)
    discovered = registry.discover()
    if registry.diagnostics() or len(discovered) != len(manifests):
        raise SystemExit(
            "wheel plugin discovery mismatch: "
            f"manifests={len(manifests)} discovered={len(discovered)} "
            f"diagnostics={registry.diagnostics()}"
        )
    names = sorted(meta.name for meta in discovered)
    required = {"rag-interface", "harness-core"}
    if not required.issubset(names):
        raise SystemExit(
            f"wheel is missing required plugins: {sorted(required - set(names))}"
        )
    return names


def check_external_install(target: Path, temp: Path, opentui: bool) -> None:
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(("SM_", "SUPERMEDICINE_"))
    }
    env.update(
        PYTHONPATH=str(target),
        PYTHONDONTWRITEBYTECODE="1",
        PYTHONUTF8="1",
        HOME=str(temp),
        USERPROFILE=str(temp),
        XDG_DATA_HOME=str(temp / "xdg"),
        LOCALAPPDATA=str(temp / "appdata"),
    )

    def run(*args: str, stdin: str | None = None) -> str:
        process = subprocess.run(
            [sys.executable, "-S", *args],
            cwd=temp,
            env=env,
            input=stdin,
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=60,
        )
        if process.returncode:
            raise SystemExit(f"{args} failed: {process.stdout}\n{process.stderr}")
        return process.stdout + process.stderr

    run("-c", "from pypdf import PdfReader; from desktop.__main__ import main")
    status = run("-m", "cli", "status")
    if "Harness OK" not in status or "RAG OK" not in status:
        raise SystemExit(f"wheel runtime unavailable: {status}")
    if opentui:
        run(
            "-c",
            "from core.tui.opentui_runtime import smoke_opentui_runtime; "
            "r=smoke_opentui_runtime(); "
            "assert not r.returncode and 'SUPERMEDICINE_OPENTUI_SMOKE_OK' in r.stdout, r.stderr",
        )

    destination = temp / "installed"
    run("-m", "install", stdin=f"{destination}\n")
    for name in (
        "package-lock.json",
        "core/tui/opentui/main.ts",
        "core/tui/opentui/activity.ts",
        "core/tui/notices/opentui/LICENSE-FFMPEG",
        "core/tui/notices/opentui/FFMPEG-SOURCE.md",
        "THIRD_PARTY_NOTICES.md",
        "uninstall_entry.py",
        "gui_entry.py",
    ):
        if not (destination / name).is_file():
            raise SystemExit(f"incomplete installed payload: {name}")
    run(str(destination / "cli_entry.py"), "status")
    for directory in (".supermedicine", "workspaces"):
        if (target / directory).exists():
            raise SystemExit(f"wheel wrote project data into the package: {directory}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("target", type=Path)
    parser.add_argument(
        "--opentui", action="store_true", help="Require local npm dependencies and Bun"
    )
    args = parser.parse_args(argv)
    target = args.target.resolve()
    if not target.is_dir():
        parser.error(f"wheel install target does not exist: {target}")

    sys.path.insert(0, str(target))
    names = check_resources(target)
    with tempfile.TemporaryDirectory(prefix="supermedicine-wheel-") as temp:
        check_external_install(target, Path(temp), args.opentui)
    print(
        json.dumps(
            {
                "plugins": names,
                "manifest_count": len(names),
                "external_install": True,
                "opentui": args.opentui,
            }
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
