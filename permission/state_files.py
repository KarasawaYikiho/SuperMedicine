"""Shared state paths, writer locks and atomic snapshots for agents and core."""

from __future__ import annotations

import errno
import os
import stat
import sys
import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from pathlib import Path
from tempfile import NamedTemporaryFile
from typing import TypeVar

IS_POSIX = os.name == "posix"
_T = TypeVar("_T")
_WINDOWS_DEVICES = {"CON", "NUL", "AUX", "PRN", "CONIN$", "CONOUT$"} | {
    prefix + digit for prefix in ("COM", "LPT") for digit in "123456789¹²³"
}


def state_path(root: Path, *names: str) -> Path:
    """Join individual names below a trusted state directory, without link aliases."""
    path = root
    for name in names:
        if (not isinstance(name, str) or not name or name.endswith((" ", "."))
                or name.partition(".")[0].rstrip().upper() in _WINDOWS_DEVICES
                or any(c in '<>:"/\\|?*' or ord(c) < 32 for c in name)):
            raise ValueError("Invalid state path component")
        path = path / name
        try:
            info = path.lstat()
        except FileNotFoundError:
            continue
        if (stat.S_ISLNK(info.st_mode)
                or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
                or (not stat.S_ISDIR(info.st_mode)
                    and (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1))):
            raise ValueError("Unsafe state file or directory")
    return path


def _retry_snapshot_access(operation: Callable[[], _T]) -> _T:
    """Bound Windows sharing retries on both sides of an atomic replacement."""
    for attempt in range(13):
        try:
            return operation()
        except OSError as exc:
            # Windows open() can report plain CRT EACCES without a winerror.
            # Never reinterpret an explicit unrelated code or a POSIX denial.
            code = getattr(exc, "winerror", None)
            sharing = code in {5, 32, 33} or (
                code is None and not IS_POSIX and exc.errno == errno.EACCES
            )
            if not sharing or attempt == 12:
                raise
            time.sleep(min(0.004 * 2**attempt, 0.1))
    raise AssertionError("unreachable")


def read_snapshot(path: Path) -> str:
    """Close the file before parsing, minimizing time blocking other writers."""
    return _retry_snapshot_access(lambda: path.read_text(encoding="utf-8"))


def read_snapshot_bytes(path: Path) -> bytes:
    """Read a complete binary snapshot under the same Windows retry policy."""
    return _retry_snapshot_access(path.read_bytes)


@contextmanager
def exclusive_writer(lock_file: Path) -> Iterator[None]:
    """Lock a stable sibling, not the data file whose inode is replaced."""
    with lock_file.open("a+b") as handle:
        if sys.platform == "win32":
            import msvcrt

            # Windows can lock a byte past EOF. Two writers initializing an
            # empty file before locking can otherwise race on the first flush.
            handle.seek(0)
            deadline = time.monotonic() + 10
            delay = 0.002
            while True:
                try:
                    msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
                    break
                except OSError as exc:
                    if exc.errno not in (errno.EACCES, errno.EDEADLK) or time.monotonic() >= deadline:
                        raise
                    # CRT LK_LOCK sleeps a whole second even for short updates.
                    time.sleep(delay)
                    delay = min(0.05, delay * 2)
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
        _retry_snapshot_access(lambda: temporary_path.replace(path))
    finally:
        temporary_path.unlink(missing_ok=True)
