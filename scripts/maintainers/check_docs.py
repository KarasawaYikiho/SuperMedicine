#!/usr/bin/env python3
"""Validate the repository's formal Markdown documentation contract."""

from __future__ import annotations

import ast
import json
import re
import sys
from collections import Counter
from pathlib import Path
from urllib.parse import unquote

import yaml

REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
if str(REPOSITORY_ROOT) not in sys.path:
    sys.path.insert(0, str(REPOSITORY_ROOT))

from scripts.maintainers.repository_files import repository_files  # noqa: E402


MANIFEST_PATH = REPOSITORY_ROOT / "docs" / "manifest.yaml"
LINK_RE = re.compile(r"!?\[[^\]]*]\(([^)]+)\)")
HEADING_RE = re.compile(r"^#{1,6}\s+(.+?)\s*#*\s*$", re.MULTILINE)
FENCE_RE = re.compile(r"^```(\w*)[^\n]*\n(.*?)^```\s*$", re.MULTILINE | re.DOTALL)
ID_RE = re.compile(r'<a\s+id="([^"]+)"')
GENERATED_METADATA_START = "<!-- BEGIN GENERATED: release-metadata -->"
GENERATED_METADATA_END = "<!-- END GENERATED: release-metadata -->"
README_ANCHORS = ("product", "safety", "install", "quickstart", "documentation", "license")


def _manifest() -> dict:
    return yaml.safe_load(MANIFEST_PATH.read_text(encoding="utf-8"))


def _git_paths() -> dict[str, str]:
    paths = repository_files(REPOSITORY_ROOT)
    return {path.casefold(): path for path in paths}


def _slug(heading: str) -> str:
    text = re.sub(r"<[^>]+>", "", heading).strip().lower()
    text = re.sub(r"[^\w\-\s\u4e00-\u9fff]", "", text)
    return re.sub(r"[\s_]+", "-", text).strip("-")


def _target_path(markdown: Path, raw_target: str) -> Path | None:
    target = raw_target.strip().strip("<>")
    lower = target.lower()
    if (
        not target
        or target.startswith("#")
        or "://" in target
        or lower.startswith(("mailto:", "tel:", "data:"))
    ):
        return None
    target = unquote(target.split("#", maxsplit=1)[0])
    if not target:
        return None
    return (markdown.parent / target).resolve()


def _formal_paths(manifest: dict) -> list[str]:
    return [str(record["path"]).replace("\\", "/") for record in manifest["documents"]]


def _validate_blocks(relative: str, text: str, errors: list[str]) -> str:
    """Check structured examples without executing untrusted Markdown."""
    if relative.startswith("adapters/"):
        sections = text.split("---\n", 2)
        try:
            data = yaml.safe_load(sections[1]) if len(sections) == 3 and not sections[0] else None
            if not isinstance(data, dict) or not data.get("description") or not (
                data.get("name") or data.get("agent_id")
            ):
                errors.append(f"{relative}: missing adapter metadata")
        except yaml.YAMLError:
            errors.append(f"{relative}: malformed adapter metadata")
    for block in FENCE_RE.finditer(text):
        language, example = block.groups()
        try:
            if language == "python":
                ast.parse(example)
            elif language == "json":
                json.loads(example)
            elif language == "yaml":
                yaml.safe_load(example)
        except (SyntaxError, ValueError, yaml.YAMLError) as exc:
            errors.append(f"{relative}: invalid {language} example: {exc}")
    prose = FENCE_RE.sub("", text)
    if re.search(r"^```", prose, re.MULTILINE):
        errors.append(f"{relative}: unmatched code fence")
    return prose


def check_docs() -> list[str]:
    errors: list[str] = []
    manifest = _manifest()
    formal_paths = _formal_paths(manifest)
    git_paths = _git_paths()

    if len(formal_paths) != len(set(formal_paths)):
        errors.append("docs/manifest.yaml: duplicate document path")

    expected_docs = {
        path.replace("\\", "/")
        for path in git_paths.values()
        if path.lower().endswith(".md")
    }
    missing_from_manifest = sorted(expected_docs - set(formal_paths))
    if missing_from_manifest:
        errors.append(
            "docs/manifest.yaml: unindexed formal documents: "
            + ", ".join(missing_from_manifest)
        )
    install = json.loads((REPOSITORY_ROOT / "install.json").read_text(encoding="utf-8"))
    payload = set(install["components"]["cli"]["files"])
    required = {p for p in formal_paths if p.startswith("docs/") or "/" not in p}
    missing = sorted((required | {"docs/manifest.yaml", "feature_manifest.json"}) - payload)
    if missing:
        errors.append("install.json: missing offline documentation: " + ", ".join(missing))
    anchors_by_path: dict[str, set[str]] = {}
    fragments: list[tuple[str, str, str]] = []

    records = {str(record["path"]).replace("\\", "/"): record for record in manifest["documents"]}
    for relative in formal_paths:
        path = REPOSITORY_ROOT / relative
        if not path.is_file():
            errors.append(f"{relative}: manifest path does not exist")
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeDecodeError as exc:
            errors.append(f"{relative}: invalid UTF-8 at byte {exc.start}")
            continue

        text = _validate_blocks(relative, text, errors)
        anchors = [_slug(value) for value in HEADING_RE.findall(text)]
        anchors_by_path[relative] = set(anchors) | set(ID_RE.findall(text))
        if records[relative].get("role") not in {"release-history", "immutable-history"}:
            duplicates = sorted(
                anchor
                for anchor, count in Counter(anchors).items()
                if anchor and count > 1
            )
            if duplicates:
                errors.append(
                    f"{relative}: duplicate heading anchors: {', '.join(duplicates)}"
                )

        for match in LINK_RE.finditer(text):
            raw_target = match.group(1).strip()
            normalized = raw_target.replace("\\", "/")
            if (
                normalized.startswith(("Temp/", "docs/archive/"))
                or re.match(r"^[A-Za-z]:[/\\]", raw_target)
                or normalized.startswith("/")
            ):
                errors.append(f"{relative}: forbidden local/archive link: {raw_target}")
                continue
            linked = path if raw_target.startswith("#") else _target_path(path, raw_target)
            if linked is None:
                continue
            try:
                linked_relative = linked.relative_to(REPOSITORY_ROOT).as_posix()
            except ValueError:
                errors.append(f"{relative}: link escapes repository: {raw_target}")
                continue
            canonical = git_paths.get(linked_relative.casefold())
            if canonical is None or not linked.is_file():
                errors.append(f"{relative}: missing relative link: {raw_target}")
            elif canonical is not None and canonical != linked_relative:
                errors.append(
                    f"{relative}: link path case mismatch: {raw_target} -> {canonical}"
                )
            elif "#" in raw_target and canonical.lower().endswith(".md"):
                fragments.append((relative, canonical, unquote(raw_target.partition("#")[2])))

    for source, target, anchor in fragments:
        if anchor not in anchors_by_path.get(target, set()):
            errors.append(f"{source}: missing heading: {target}#{anchor}")

    for readme_name in ("README.md", "README.zh-CN.md"):
        text = (REPOSITORY_ROOT / readme_name).read_text(encoding="utf-8")
        for anchor in README_ANCHORS:
            if f'<a id="{anchor}"></a>' not in text:
                errors.append(f"{readme_name}: missing structure anchor: {anchor}")
        if text.count(GENERATED_METADATA_START) != 1 or text.count(
            GENERATED_METADATA_END
        ) != 1:
            errors.append(f"{readme_name}: invalid generated release metadata block")

    architecture = (
        REPOSITORY_ROOT / "docs" / "architecture" / "ARCHITECTURE.md"
    ).read_text(encoding="utf-8")
    version = _project_version()
    if version in architecture:
        errors.append(
            "docs/architecture/ARCHITECTURE.md: current release version is not architecture"
        )

    return errors


def _project_version() -> str:
    try:
        import tomllib
    except ModuleNotFoundError:  # pragma: no cover - Python 3.10
        import tomli as tomllib  # type: ignore[import-not-found,no-redef]

    with (REPOSITORY_ROOT / "pyproject.toml").open("rb") as stream:
        return str(tomllib.load(stream)["project"]["version"])


def main() -> int:
    errors = check_docs()
    for error in errors:
        print(error)
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
