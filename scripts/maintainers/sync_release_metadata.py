#!/usr/bin/env python3
"""Check or update the small set of release metadata mirrors."""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - Python 3.10
    import tomli as tomllib  # type: ignore[import-not-found,no-redef]


REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
if not __package__ and str(REPOSITORY_ROOT) not in sys.path:
    sys.path.insert(0, str(REPOSITORY_ROOT))

from scripts.ci.release_version import api_version as version_number  # noqa: E402
from scripts.ci.release_version import release_names  # noqa: E402


START = "<!-- BEGIN GENERATED: release-metadata -->"
END = "<!-- END GENERATED: release-metadata -->"
JSON_VERSION = re.compile(r'^(\s*"version"\s*:\s*)"[^"]*"', re.MULTILINE)


def project_version() -> str:
    with (REPOSITORY_ROOT / "pyproject.toml").open("rb") as stream:
        return str(tomllib.load(stream)["project"]["version"])


def release_versions(version: str) -> tuple[str, str]:
    return release_names(version)[0], version_number(version)


def _replace_block(text: str, body: str) -> str:
    start = text.find(START)
    end = text.find(END)
    if start < 0 or end < start:
        raise ValueError("missing or invalid generated release metadata markers")
    end += len(END)
    return text[:start] + f"{START}\n{body}\n{END}" + text[end:]


def _replace_json_version(text: str, version: str) -> str:
    """Update only the top-level version field and preserve reviewed formatting."""
    updated, count = JSON_VERSION.subn(rf'\g<1>"{version}"', text, count=1)
    if count != 1 or json.loads(updated).get("version") != version:
        raise ValueError("missing or invalid top-level JSON version field")
    return updated


def _replace_once(text: str, pattern: str, replacement: str) -> str:
    updated, count = re.subn(pattern, replacement, text, count=1, flags=re.MULTILINE)
    if count != 1:
        raise ValueError(f"release metadata marker not found: {pattern}")
    return updated


def native_mirrors(package_version: str) -> dict[Path, str]:
    """Mirror the local package only, leaving dependency versions untouched."""
    _, api_version = release_versions(package_version)
    version = f"{api_version}-beta.0"
    names = {
        "Cargo.toml": r"\[package\]",
        "Cargo.lock": r"\[\[package\]\]",
    }
    desired = {}
    for filename, section in names.items():
        path = REPOSITORY_ROOT / filename
        text = path.read_text(encoding="utf-8")
        pattern = rf'(^\s*{section}\s*\nname = "supermedicine"\s*\nversion = )"[^"]+"'
        updated, count = re.subn(pattern, rf'\g<1>"{version}"', text, flags=re.MULTILINE)
        if count != 1:
            raise ValueError(f"{filename} must contain exactly one native package entry")
        packages = tomllib.loads(updated)["package"]
        if isinstance(packages, dict):
            packages = [packages]
        local = [p for p in packages if p.get("name") == "supermedicine" and "source" not in p]
        if len(local) != 1 or local[0]["version"] != version:
            raise ValueError(f"{filename} has no unambiguous local native package")
        desired[path] = updated
    return desired


def desired_files() -> dict[Path, str]:
    version = project_version()
    public_version, api_version = release_versions(version)
    desired = native_mirrors(version)
    downloads = "https://github.com/KarasawaYikiho/SuperMedicine/releases"
    readmes = {
        REPOSITORY_ROOT / "README.md": f"Source version **{public_version}** · [Downloads]({downloads})",
        REPOSITORY_ROOT / "README.zh-CN.md": f"源码版本 **{public_version}** · [下载发布包]({downloads})",
    }
    for path, body in readmes.items():
        desired[path] = _replace_block(path.read_text(encoding="utf-8"), body)

    for relative in ("install.json", "adapters/opencode/plugin.json"):
        path = REPOSITORY_ROOT / relative
        current = path.read_text(encoding="utf-8")
        desired[path] = _replace_json_version(current, version)

    replacements = {
        "core/__init__.py": (
            (r'^__version__ = "[^"]+"$', f'__version__ = "{version}"'),
            (r'^PUBLIC_VERSION = "[^"]+"$', f'PUBLIC_VERSION = "{public_version}"'),
            (r'^API_VERSION = "[^"]+"$', f'API_VERSION = "{api_version}"'),
        ),
        "CHANGELOG.md": (
            (
                r"^Source version \*\*[^*]+\*\*\.$",
                f"Source version **{public_version}**.",
            ),
        ),
        "SECURITY.md": (
            (
                r"^This policy applies to \*\*[^*]+\*\*\.$",
                f"This policy applies to **{public_version}**.",
            ),
        ),
        "docs/guides/INSTALL.md": (
            (
                r"^SuperMedicine \*\*[^*]+\*\*\.$",
                f"SuperMedicine **{public_version}**.",
            ),
        ),
    }
    for relative, rules in replacements.items():
        path = REPOSITORY_ROOT / relative
        updated = path.read_text(encoding="utf-8")
        for pattern, replacement in rules:
            updated = _replace_once(updated, pattern, replacement)
        desired[path] = updated
    return desired


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--write", action="store_true")
    args = parser.parse_args(argv)

    stale: list[str] = []
    for path, desired in desired_files().items():
        current = path.read_text(encoding="utf-8")
        if current == desired:
            continue
        stale.append(path.relative_to(REPOSITORY_ROOT).as_posix())
        if args.write:
            path.write_text(desired, encoding="utf-8", newline="")

    if stale and args.check:
        for relative in stale:
            print(f"stale release metadata: {relative}")
        return 1
    if args.write:
        for relative in stale:
            print(f"updated release metadata: {relative}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
