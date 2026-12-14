"""Generate concise release notes from Git history."""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

REPOSITORY_ROOT = Path(__file__).resolve().parents[2]


def _git(*args: str) -> str:
    return subprocess.run(
        ["git", *args],
        cwd=REPOSITORY_ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()


def release_notes(tag: str) -> str:
    if not re.fullmatch(r"Beta[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError(f"invalid release tag: {tag!r}")
    ref = f"refs/tags/{tag}"
    # A newer release on another branch must never define this changelog.
    candidates = _git(
        "tag", "--list", "Beta*", "--merged", ref, "--sort=-v:refname"
    ).splitlines()
    previous = next(
        (
            name
            for name in candidates
            if name != tag and re.fullmatch(r"Beta[0-9]+\.[0-9]+\.[0-9]+", name)
        ),
        None,
    )
    revision = f"refs/tags/{previous}..{ref}" if previous else ref
    log = _git("log", "--no-merges", "--pretty=format:- %s (%h)", revision, "--")
    if not log:
        log = "No commit summary was available for this release."
    return f"## Changes\n\n{log}\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)
    args.output.write_text(release_notes(args.tag), encoding="utf-8", newline="")
    return 0


if __name__ == "__main__":
    sys.exit(main())
