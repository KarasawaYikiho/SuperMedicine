"""Read the release section from the validated Git tree."""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
_TAG = re.compile(r"(v|Beta)([0-9]+)\.([0-9]+)\.([0-9]+)")


def _git(*args: str) -> str:
    return subprocess.run(
        ["git", *args],
        cwd=REPOSITORY_ROOT,
        check=True,
        capture_output=True,
        encoding="utf-8",
    ).stdout.strip()


def _order(tag: str) -> tuple[int, int, int, bool]:
    match = _TAG.fullmatch(tag)
    if match is None:
        raise ValueError(f"invalid release tag: {tag!r}")
    prefix, major, minor, patch = match.groups()
    return int(major), int(minor), int(patch), prefix == "v"


def release_notes(tag: str, *, dry_run: bool = False) -> str:
    current = _order(tag)
    ref = "HEAD" if dry_run else f"refs/tags/{tag}"
    # Only compare earlier releases in the selected commit's history.
    candidates = _git("tag", "--list", "Beta*", "v*", "--merged", ref).splitlines()
    previous = max(
        (t for t in candidates if _TAG.fullmatch(t) and _order(t) < current),
        key=_order,
        default=None,
    )
    if tag.startswith("v"):
        changelog = _git("show", f"{ref}:CHANGELOG.md")
        sections = re.findall(
            rf"^## \[{re.escape(tag)}\](?: - [^\n]+)?\n(.*?)(?=^## |\Z)",
            changelog,
            re.MULTILINE | re.DOTALL,
        )
        if len(sections) != 1 or not sections[0].strip():
            raise ValueError(f"expected one non-empty CHANGELOG.md section for {tag}")
        repository = os.environ.get("GITHUB_REPOSITORY", "KarasawaYikiho/SuperMedicine")
        base = f"https://github.com/{repository}"
        # Relative Markdown links in the changelog point into the tagged source.
        body = re.sub(
            r"\]\((?![a-zA-Z]+:|/|#)([^)\s]+)\)",
            lambda m: f"]({base}/blob/{tag}/{m[1]})",
            sections[0].strip(),
        )
        if previous:
            body += f"\n\n[完整变更 · {previous} → {tag}]({base}/compare/{previous}...{tag})"
        return body + "\n"

    # Preserve the historical Beta release format for old tags.
    revision = f"refs/tags/{previous}..{ref}" if previous else ref
    log = _git("log", "--no-merges", "--pretty=format:- %s (%h)", revision, "--")
    if not log:
        log = "No commit summary was available for this release."
    return f"## Changes\n\n{log}\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--dry-run", action="store_true", help="Read the validated HEAD before tagging")
    args = parser.parse_args(argv)
    args.output.write_text(release_notes(args.tag, dry_run=args.dry_run), encoding="utf-8", newline="")
    return 0


if __name__ == "__main__":
    sys.exit(main())
