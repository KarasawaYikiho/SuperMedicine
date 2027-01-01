"""Assemble the Windows release ZIP and report its names to GitHub Actions."""

from __future__ import annotations

import os
import shutil
import sys
import zipfile
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - Python 3.10
    import tomli as tomllib  # type: ignore[import-not-found,no-redef]

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from scripts.ci._packaging_common import (
    RELEASE_EXECUTABLES,
    copy_executables,
    copy_include_dirs,
    copy_include_files,
)
from scripts.ci._packaging_common import REPOSITORY_ROOT as _REPO_ROOT
from scripts.ci.release_version import release_names
from scripts.ci.relink_sources import fetch_sources


def main() -> None:
    root = _REPO_ROOT

    version = tomllib.loads(
        (root / "pyproject.toml").read_text(encoding="utf-8")
    )["project"]["version"]
    release_label, release_title, archive_name = release_names(version)
    release_dir_name = f"SuperMedicine v{version}"

    stage = root / ".release-zip-stage" / release_dir_name
    if stage.parent.exists():
        shutil.rmtree(stage.parent)
    stage.mkdir(parents=True)

    copy_executables(root, stage, RELEASE_EXECUTABLES)
    copy_include_files(root, stage)
    copy_include_dirs(root, stage)
    shutil.copy2(root / "NATIVE_NOTICES.txt", stage / "NATIVE_NOTICES.txt")
    fetch_sources(stage)

    archive_path = root / archive_name
    if archive_path.exists():
        archive_path.unlink()
    with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for source in sorted(stage.rglob("*")):
            if source.is_file():
                archive.write(source, source.relative_to(stage.parent).as_posix())

    shutil.rmtree(stage.parent)
    print(f"Created {archive_name}")

    github_output = os.environ.get("GITHUB_OUTPUT")
    if github_output:
        with open(github_output, "a", encoding="utf-8") as output:
            output.write(f"release_label={release_label}\n")
            output.write(f"release_title={release_title}\n")
            output.write(f"archive_name={archive_name}\n")


if __name__ == "__main__":
    main()
