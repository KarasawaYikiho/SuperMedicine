"""Verify the built archive and bind its exact bytes to a tagged source."""

from __future__ import annotations

import argparse
import hashlib
import json
import stat
import subprocess
import sys
import zipfile
from pathlib import Path

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from scripts.ci.validate_release_tag import package_version, validate

REQUIRED_MEMBERS = {
    "install.py",
    "install_entry.py",
    "install.json",
    "pyproject.toml",
    "core/__init__.py",
    "installer/__init__.py",
    "dist/SuperMedicine.exe",
    "SuperMedicineGUI.exe",
    "SuperMedicineInstaller.exe",
}


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify(archive: Path, checksum: Path) -> dict[str, object]:
    for path in (archive, checksum):
        if not path.is_file() or path.is_symlink():
            raise ValueError(f"missing or invalid release input: {path}")
    if checksum.name != f"{archive.name}.sha256":
        raise ValueError("release checksum filename mismatch")
    digest = sha256(archive)
    # Accept both the Windows runner's CRLF and Unix LF, but only one entry.
    declaration = checksum.read_bytes()
    expected = f"{digest}  {archive.name}".encode("ascii")
    if declaration not in (expected, expected + b"\n", expected + b"\r\n"):
        raise ValueError("release archive checksum or filename mismatch")

    root = f"SuperMedicine v{package_version()}"
    members: set[str] = set()
    try:
        with zipfile.ZipFile(archive) as bundle:
            for item in bundle.infolist():
                # ZipInfo.filename normalizes backslashes on Windows and
                # truncates NULs. Validate the original central-directory
                # spelling as well, before normalizing or extracting anything.
                name = item.orig_filename
                parts = name.split("/")
                if (
                    name != item.filename
                    or len(parts) < 2
                    or parts[0] != root
                    or any(part in {"", ".", ".."} for part in parts)
                    or "\\" in name
                    or ":" in name
                    or stat.S_ISLNK(item.external_attr >> 16)
                ):
                    raise ValueError(f"invalid release archive member: {name!r}")
                relative = "/".join(parts[1:])
                if relative in members:
                    raise ValueError(f"duplicate release archive member: {relative!r}")
                if relative in REQUIRED_MEMBERS and not item.file_size:
                    raise ValueError(f"empty release archive member: {relative!r}")
                members.add(relative)
            missing = sorted(REQUIRED_MEMBERS - members)
            if missing:
                raise ValueError(
                    f"release archive is missing required members: {missing}"
                )
            if bundle.testzip() is not None:
                raise ValueError("release archive member failed CRC check")
    except zipfile.BadZipFile as exc:
        raise ValueError("invalid release archive") from exc
    return {
        "archive": archive.name,
        "sha256": digest,
        "checksum_sha256": hashlib.sha256(declaration).hexdigest(),
        "root": root,
        "members": sorted(members),
    }


def verification_report(
    archive: Path, checksum: Path, tag: str, sha: str, *, dry_run: bool
) -> dict[str, object]:
    identity = validate(tag, sha, dry_run=dry_run, allow_non_tag=dry_run)
    if tag != identity["release_label"] or archive.name != identity["archive_name"]:
        raise ValueError("release artifact or tag does not match package version")
    return {**verify(archive, checksum), "tag": tag, "source_sha": sha}


def report_bytes(report: dict[str, object]) -> bytes:
    return (json.dumps(report, indent=2, sort_keys=True) + "\n").encode("utf-8")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--checksum", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--sha", required=True)
    args = parser.parse_args(argv)
    try:
        # The read-only verification job also runs on untagged master builds.
        report = verification_report(
            args.archive, args.checksum, args.tag, args.sha, dry_run=True
        )
        args.report.write_bytes(report_bytes(report))
    except (ValueError, OSError, subprocess.CalledProcessError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1
    print(f"Verified {args.archive.name}: {report['sha256']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
