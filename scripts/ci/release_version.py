"""Derive public GitHub Release names from the package version."""

from __future__ import annotations

import re


_VERSION = re.compile(r"((?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2})(b0)?")


def release_names(version: str) -> tuple[str, str, str]:
    match = _VERSION.fullmatch(version)
    if match is None:
        raise ValueError(f"unsupported release version: {version!r}")
    api_version, beta = match.groups()
    release_label = f"Beta{api_version}" if beta else f"v{api_version}"
    return (
        release_label,
        f"Beta {api_version}" if beta else f"SuperMedicine {release_label}",
        f"SuperMedicine.{release_label}.zip",
    )


__all__ = ["release_names"]
