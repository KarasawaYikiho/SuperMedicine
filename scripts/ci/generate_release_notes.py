"""Read the release section from the validated Git tree."""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
if not __package__:
    sys.path.insert(0, str(REPOSITORY_ROOT))

from scripts.ci.release_version import tag_order  # noqa: E402


def _git(*args: str) -> str:
    return subprocess.run(
        ["git", *args],
        cwd=REPOSITORY_ROOT,
        check=True,
        capture_output=True,
        encoding="utf-8",
    ).stdout.strip()


def _previous_tag(ref: str, current: tuple[int, int, int]) -> str | None:
    candidates = {}
    for name in _git("tag", "--list", "Beta*", "--merged", ref).splitlines():
        try:
            order = tag_order(name)
        except ValueError:
            continue
        if order < current:
            candidates[order] = name
    return candidates[max(candidates)] if candidates else None


def changelog_section(changelog: str, tag: str) -> str:
    """Read one exact heading, including an unterminated final line."""
    sections = re.findall(
        rf"^## \[{re.escape(tag)}\](?: - [^\n]+)?\n(.*?)(?=^## |\Z)",
        changelog + "\n",
        re.MULTILINE | re.DOTALL,
    )
    if len(sections) != 1 or not sections[0].strip():
        raise ValueError(f"expected one non-empty CHANGELOG.md section for {tag}")
    return sections[0].strip()


def release_notes(tag: str, *, dry_run: bool = False) -> str:
    current = tag_order(tag)
    ref = "HEAD" if dry_run else f"refs/tags/{tag}"
    previous = _previous_tag(ref, current)
    changelog = _git("show", f"{ref}:CHANGELOG.md")
    section = changelog_section(changelog, tag)
    repository = os.environ.get("GITHUB_REPOSITORY", "KarasawaYikiho/SuperMedicine")
    base = f"https://github.com/{repository}"
    # Relative Markdown links in the changelog point into the tagged source.
    body = re.sub(
        r"\]\((?![a-zA-Z]+:|/|#)([^)\s]+)\)",
        lambda m: f"]({base}/blob/{tag}/{m[1]})",
        section,
    )
    if previous:
        body += f"\n\n[完整变更 · {previous} → {tag}]({base}/compare/{previous}...{tag})"
    return body + "\n"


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
