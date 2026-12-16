"""Crash-safe replacement and local cross-process writer coordination."""

from __future__ import annotations

import json
import sys
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Iterator

from core.secure_files import atomic_write as atomic_write


@contextmanager
def exclusive_writer(lock_file: Path) -> Iterator[None]:
    """Lock a stable sibling, not the data file whose inode is replaced."""
    with lock_file.open("a+b") as handle:
        if sys.platform == "win32":
            import msvcrt

            if not handle.tell():
                handle.write(b"\0")
                handle.flush()
            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_LOCK, 1)
            try:
                yield
            finally:
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(handle.fileno(), fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(handle.fileno(), fcntl.LOCK_UN)


def atomic_json_write(path: Path, data: Any) -> None:
    text = json.dumps(data, ensure_ascii=False, sort_keys=True, indent=2)
    atomic_write(path, (text + "\n").encode("utf-8"))
