"""File helpers shared with agents, plus config-specific permissions."""

from __future__ import annotations

import os
from pathlib import Path

from permission.state_files import (
    atomic_write,
    exclusive_writer,
    read_snapshot,
    read_snapshot_bytes,
    state_path,
)

__all__ = [
    "atomic_write", "exclusive_writer", "read_snapshot", "read_snapshot_bytes",
    "secure_config_permissions", "state_path",
]

IS_POSIX = os.name == "posix"


def secure_config_permissions(config_path: Path) -> None:
    """Restrict a persisted config and its directory to its POSIX owner."""
    if not IS_POSIX:
        return
    path = Path(config_path)
    os.chmod(path.parent, 0o700)
    os.chmod(path, 0o600)
