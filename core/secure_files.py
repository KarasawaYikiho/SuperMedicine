"""Operating-system permission helpers for files that can contain secrets."""

from __future__ import annotations

import os
import sys
import time
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path
from tempfile import NamedTemporaryFile

IS_POSIX = os.name == "posix"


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


def atomic_write(path: Path, content: bytes) -> None:
    """Readers see either the complete old value or the complete new one."""
    temporary = NamedTemporaryFile("wb", dir=path.parent, delete=False)
    temporary_path = Path(temporary.name)
    try:
        with temporary:
            temporary.write(content)
            temporary.flush()
            os.fsync(temporary.fileno())
        # Windows readers can briefly prevent replacing their open destination.
        # Retain the same fsynced file and the caller's writer lock while waiting;
        # never delete the previous snapshot, even on a persistent denial.
        for attempt in range(13):
            try:
                temporary_path.replace(path)
                break
            except OSError as exc:
                if getattr(exc, "winerror", None) not in {5, 32, 33} or attempt == 12:
                    raise
                time.sleep(min(0.004 * 2**attempt, 0.1))
    finally:
        temporary_path.unlink(missing_ok=True)


def secure_config_permissions(config_path: Path) -> None:
    """Restrict a persisted config and its directory to its POSIX owner."""
    if not IS_POSIX:
        return
    path = Path(config_path)
    os.chmod(path.parent, 0o700)
    os.chmod(path, 0o600)
