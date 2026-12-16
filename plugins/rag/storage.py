"""Crash-safe replacement and local cross-process writer coordination."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from core.secure_files import (
    atomic_write as atomic_write,
    exclusive_writer as exclusive_writer,
    read_snapshot as read_snapshot,
    read_snapshot_bytes as read_snapshot_bytes,
)


def atomic_json_write(path: Path, data: Any, *, compact: bool = False) -> None:
    text = json.dumps(
        data, ensure_ascii=False, sort_keys=True,
        indent=None if compact else 2, separators=(",", ":") if compact else None,
    )
    atomic_write(path, (text + "\n").encode("utf-8"))
