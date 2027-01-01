"""Stage the application files embedded in the Windows installer."""

from __future__ import annotations

import shutil
import sys
from pathlib import Path

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from scripts.ci._packaging_common import (
    PAYLOAD_EXECUTABLES,
    copy_executables,
    copy_include_dirs,
    copy_include_files,
)
from scripts.ci._packaging_common import REPOSITORY_ROOT as _REPO_ROOT

STAGE_DIR = ".installer-payload-stage"
PAYLOAD_SUBDIR = "release_payload"


def main() -> None:
    root = _REPO_ROOT
    stage = root / STAGE_DIR
    payload = stage / PAYLOAD_SUBDIR

    if stage.exists():
        shutil.rmtree(stage)
    payload.mkdir(parents=True)

    copy_executables(root, payload, PAYLOAD_EXECUTABLES)
    copy_include_files(root, payload)
    copy_include_dirs(root, payload)

    print(f"Installer payload staged at: {payload}")


if __name__ == "__main__":
    main()
