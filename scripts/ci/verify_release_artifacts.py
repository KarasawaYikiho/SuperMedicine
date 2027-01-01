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
from typing import IO

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from scripts.ci import validate_release_tag
from scripts.ci._packaging_common import (
    INCLUDE_DIRS,
    INCLUDE_FILES,
    RELEASE_EXECUTABLES,
    should_exclude,
)
from scripts.ci.check_opentui_dependencies import NOTICE_FILES
from scripts.ci.relink_sources import SOURCES
from scripts.ci.validate_release_tag import package_version, validate

EXECUTABLES = set(RELEASE_EXECUTABLES)
NATIVE_RESOURCES = {"NATIVE_NOTICES.txt"}
REQUIRED_MEMBERS = {
    *EXECUTABLES, *INCLUDE_FILES, *NOTICE_FILES, *NATIVE_RESOURCES, *SOURCES,
    "core/__init__.py", "installer/__init__.py", "installer/entrypoint.py",
    "installer/component_installer.py", "installer/exe_release.py",
    "permission/default_policy.yaml", "plugins/rag/plugin.yaml", "plugins/harness/plugin.yaml",
    "core/web/frontend/index.html", "core/web/frontend/app.js", "core/web/frontend/style.css",
    "core/web/frontend/records.js", "core/web/frontend/records.css",
    "core/web/frontend/reader.js", "core/web/frontend/reader.css",
    "core/conversation.py", "core/llm_output.py", "core/logs/formatting.py",
    "core/web/appearance.py", "core/web/conversation.py", "core/web/reader_stream.py",
    "core/tui/opentui/activity.ts", "core/web/frontend/appearance.js",
    "core/web/frontend/context.js", "core/web/frontend/context.css",
    "core/web/frontend/record-templates.json", "core/tui/opentui_runtime.mjs",
}


def _verify_source_files(archive: Path, root: str, members: set[str], sha: str) -> None:
    """Compare the shipped source to the named Git tree, independent of the working copy."""
    repo = validate_release_tag.REPOSITORY_ROOT
    manifest = json.loads(subprocess.check_output(["git", "show", f"{sha}:install.json"], cwd=repo))
    docs = [p for p in manifest["components"]["cli"]["files"] if p.startswith("docs/")]
    files = set(INCLUDE_FILES).union(docs, NATIVE_RESOURCES)
    listing = subprocess.check_output(
        ["git", "ls-tree", "-r", "-z", sha], cwd=repo
    )
    objects = {}
    for entry in listing.split(b"\0"):
        if not entry:
            continue
        info, raw_name = entry.split(b"\t", 1)
        name = raw_name.decode("utf-8")
        if name not in files and name.partition("/")[0] not in INCLUDE_DIRS:
            continue
        mode, kind, oid = info.split()
        if mode not in {b"100644", b"100755"} or kind != b"blob" or should_exclude(Path(name)):
            raise ValueError(f"invalid release source: {name}")
        objects[name] = oid
    if files - objects.keys() or members != set(objects) | EXECUTABLES | set(SOURCES):
        raise ValueError("release contents do not match the source inventory")
    # Read all small tracked resources in one Git process. Generated EXEs
    # are covered by the archive checksum and the separate Windows smoke job.
    blobs = subprocess.check_output(
        ["git", "cat-file", "--batch"], cwd=repo, input=b"\n".join(objects.values()) + b"\n"
    )
    offset = 0
    with zipfile.ZipFile(archive) as bundle:
        for name, oid in objects.items():
            end = blobs.index(b"\n", offset)
            actual, kind, size = blobs[offset:end].split()
            start = end + 1
            offset = start + int(size)
            item = bundle.getinfo(f"{root}/{name}")
            if (actual != oid or kind != b"blob" or item.file_size != int(size)
                    or bundle.read(item) != blobs[start:offset]):
                raise ValueError(f"release file differs from source commit: {name}")
            offset += 1


def _stream_sha256(source: IO[bytes]) -> str:
    digest = hashlib.sha256()
    for chunk in iter(lambda: source.read(1024 * 1024), b""):
        digest.update(chunk)
    return digest.hexdigest()


def sha256(path: Path) -> str:
    with path.open("rb") as source:
        return _stream_sha256(source)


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
    binary_digests = {}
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
                # Reading each member to EOF checks its CRC. A separate testzip()
                # pass would decompress the large executables and sources twice.
                with bundle.open(item) as stream:
                    member_digest = _stream_sha256(stream)
                if relative in EXECUTABLES or relative in SOURCES:
                    if relative in SOURCES and member_digest != SOURCES[relative][0]:
                        raise ValueError(f"third-party source checksum mismatch: {relative}")
                    binary_digests[relative] = member_digest
                members.add(relative)
            missing = sorted(REQUIRED_MEMBERS - members)
            if missing:
                raise ValueError(
                    f"release archive is missing required members: {missing}"
                )
    except zipfile.BadZipFile as exc:
        raise ValueError("invalid release archive") from exc
    return {
        "archive": archive.name,
        "sha256": digest,
        "checksum_sha256": hashlib.sha256(declaration).hexdigest(),
        "root": root,
        "binary_sha256": binary_digests,
        "members": sorted(members),
    }


def verification_report(
    archive: Path, checksum: Path, tag: str, sha: str, *, dry_run: bool
) -> dict[str, object]:
    identity = validate(tag, sha, dry_run=dry_run, allow_non_tag=dry_run)
    if tag != identity["release_label"] or archive.name != identity["archive_name"]:
        raise ValueError("release artifact or tag does not match package version")
    report = verify(archive, checksum)
    members = report["members"]
    assert isinstance(members, list)
    _verify_source_files(archive, str(report["root"]), set(members), sha)
    return {**report, "tag": tag, "source_sha": sha}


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
