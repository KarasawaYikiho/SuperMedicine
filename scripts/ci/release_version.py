"""Canonical Python, Rust and GitHub names for a SuperMedicine Beta release."""

from __future__ import annotations

import re


_NUMBER = r"(?:0|[1-9][0-9]*)"
_TRIPLE = rf"{_NUMBER}\.{_NUMBER}\.{_NUMBER}"
_TAG = re.compile(rf"Beta({_TRIPLE})")


def api_version(version: str) -> str:
    match = re.fullmatch(rf"({_TRIPLE})b0", version)
    if not match:
        raise ValueError(f"unsupported release version, expected X.Y.Zb0, got {version!r}")
    return match[1]


def tag_order(tag: str) -> tuple[int, int, int]:
    match = _TAG.fullmatch(tag)
    if not match:
        raise ValueError(f"invalid release tag: {tag!r}")
    major, minor, patch = match[1].split(".")
    return int(major), int(minor), int(patch)


def release_names(version: str) -> tuple[str, str, str]:
    number = api_version(version)
    label = f"Beta{number}"
    return label, f"Beta {number}", f"SuperMedicine.{label}.zip"
