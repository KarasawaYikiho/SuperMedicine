"""Install shared source resources without writing generic files to site-packages.

Installer wrappers are ordinary py-modules, not case-only aliases. Let setuptools
copy their actual contents and generate RECORD once instead of rewriting every
wheel in dist/ (including older versions) from the git index.
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path

from setuptools.command.bdist_wheel import bdist_wheel  # type: ignore[import-untyped]
from setuptools.command.build_py import build_py as _build_py  # type: ignore[import-untyped]


def _guides(root: Path) -> list[str]:
    """Use the component allowlist, never an unrestricted scan of local docs."""
    manifest = json.loads((root / "install.json").read_text(encoding="utf-8"))
    guides = []
    for name in manifest["components"]["cli"]["files"]:
        if name.startswith("docs/") or name.endswith(".md") or name == "feature_manifest.json":
            source = root / name
            if not source.is_file() or not source.resolve().is_relative_to(root) or source.resolve() != source:
                raise ValueError(f"Invalid release resource: {name}")
            guides.append(name)
    return guides


class build_py(_build_py):
    """Keep the npm lock next to the bridge and installer metadata namespaced."""

    def get_source_files(self) -> list[str]:
        return [*super().get_source_files(), *_guides(Path(__file__).resolve().parents[1])]

    def run(self) -> None:
        super().run()
        if self.editable_mode:
            return
        root = Path(__file__).resolve().parents[1]
        target = Path(self.build_lib)
        # Ignore a retired tool in existing incremental build directories.
        (target / "plugins/tools/r_template/plugin.yaml").unlink(missing_ok=True)
        for relative in (
            "install.json",
            "package.json",
            "requirements.txt",
            "pyproject.toml",
            "setup.py",
            "MANIFEST.in",
            "scripts/packaging_hooks.py",
            *_guides(root),
            "LICENSE",
            "assets/logo.ico",
        ):
            destination = target / "installer/resources" / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(root / relative, destination)
        tui = target / "core/tui"
        package = json.loads((root / "package.json").read_text(encoding="utf-8"))
        package["scripts"] = {
            key: command.replace("core/tui/", "")
            for key, command in package.get("scripts", {}).items()
        }
        (tui / "package.json").write_text(
            json.dumps(package, indent=2) + "\n", encoding="utf-8"
        )
        shutil.copyfile(root / "package-lock.json", tui / "package-lock.json")
        # The wheel's relocated npm manifest refers to this adjacent license.
        shutil.copyfile(root / "LICENSE", tui / "LICENSE")


cmdclass = {"build_py": build_py, "bdist_wheel": bdist_wheel}
