"""Publish a new verified GitHub release, never overwrite a tag or release."""

from __future__ import annotations

import argparse
import hashlib
import http.client
import json
import os
import re
import subprocess
import sys
from contextlib import ExitStack
from pathlib import Path
from typing import Any
from urllib.parse import urlencode

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from scripts.ci.release_version import release_names
from scripts.ci.validate_release_tag import package_version
from scripts.ci.verify_release_artifacts import (
    report_bytes,
    verification_report,
)

_REPO_ROOT = Path(__file__).resolve().parents[2]


def _api(
    method: str,
    path: str,
    *,
    fields: dict[str, Any] | None = None,
    asset: Path | None = None,
) -> Any:
    """Use fixed GitHub hosts, no redirects, no implicit retries of writes."""
    repository = os.environ.get("GITHUB_REPOSITORY", "")
    token = os.environ.get("GH_TOKEN")
    if not token or not re.fullmatch(r"[\w.-]+/[\w.-]+", repository):
        raise ValueError("GH_TOKEN and GITHUB_REPOSITORY are required for publication")
    headers = {
        "Authorization": f"Bearer {token}",
        "Accept": "application/vnd.github+json",
        "User-Agent": "SuperMedicine-Release",
        "X-GitHub-Api-Version": "2026-03-10",
    }
    with ExitStack() as stack:
        host = "api.github.com"
        body: Any = None
        if asset is not None:
            host = "uploads.github.com"
            path += "?" + urlencode({"name": asset.name})
            headers["Content-Type"] = "application/octet-stream"
            headers["Content-Length"] = str(asset.stat().st_size)
            body = stack.enter_context(asset.open("rb"))
        elif fields is not None:
            headers["Content-Type"] = "application/json"
            body = json.dumps(fields).encode("utf-8")
        connection = http.client.HTTPSConnection(host, timeout=120)
        stack.callback(connection.close)
        connection.request(method, f"/repos/{repository}/{path}", body, headers)
        response = connection.getresponse()
        if response.status != (201 if method == "POST" else 200):
            raise ValueError(f"GitHub {method} {path} failed: HTTP {response.status}")
        return json.loads(response.read())


def _check_tag(tag: str) -> None:
    # Local validation already peeled annotated tags to the requested commit.
    # Compare the remote *object* as well, not an ambiguous branch or symbolic target.
    ref = f"refs/tags/{tag}"
    oid = subprocess.check_output(
        ["git", "rev-parse", "--verify", ref], cwd=_REPO_ROOT, text=True
    ).strip()
    remote = _api("GET", f"git/ref/tags/{tag}")
    if (
        not isinstance(remote, dict)
        or remote.get("ref") != ref
        or not isinstance(remote.get("object"), dict)
        or remote["object"].get("sha") != oid
    ):
        raise ValueError("remote tag changed or is missing")


def _existing_release(tag: str) -> dict[str, Any] | None:
    # The releases-by-tag endpoint omits drafts. Only a complete, successful
    # listing (with write access) can establish absence; a 404 is not enough.
    found = None
    page = 1
    while True:
        batch = _api("GET", f"releases?per_page=100&page={page}")
        if not isinstance(batch, list) or len(batch) > 100:
            raise ValueError("invalid GitHub release listing")
        for release in batch:
            if (
                not isinstance(release, dict)
                or not isinstance(release.get("tag_name"), str)
                or not release["tag_name"]
            ):
                raise ValueError("invalid GitHub release entry")
            if release["tag_name"] == tag:
                if found is not None:
                    raise ValueError("ambiguous existing releases for tag")
                found = release
        if len(batch) < 100:
            return found
        page += 1


def _check_release(
    release: dict[str, Any],
    tag: str,
    sha: str,
    release_id: int,
    *,
    draft: bool,
    digests: dict[str, str],
) -> None:
    if (
        not isinstance(release, dict)
        or release.get("id") != release_id
        or release.get("tag_name") != tag
        or release.get("name") != release_names(package_version())[1]
        or release.get("draft") is not draft
        or release.get("prerelease") is not False
        or not isinstance(release.get("assets"), list)
    ):
        raise ValueError("release identity or draft state mismatch")
    # GitHub may ignore target_commitish when the tag already exists. The
    # authoritative binding is the remote tag plus the commit-bearing report.
    target = str(release.get("target_commitish", ""))
    if re.fullmatch(r"[0-9a-fA-F]{40}", target) and target.lower() != sha:
        raise ValueError("release target commit mismatch")
    assets = release["assets"]
    if (
        len(assets) != len(digests)
        or any(
            not isinstance(asset, dict)
            or asset.get("state") != "uploaded"
            or not isinstance(asset.get("name"), str)
            for asset in assets
        )
        or {asset["name"]: asset.get("digest") for asset in assets} != digests
    ):
        raise ValueError("release asset set or SHA-256 mismatch; refusing to overwrite")


def publish(
    tag: str,
    title: str,
    notes: Path,
    archive: Path,
    checksum: Path,
    *,
    sha: str,
    report: Path,
    dry_run: bool,
) -> None:
    if title != release_names(package_version())[1]:
        raise ValueError("release title does not match package version")
    verified = verification_report(archive, checksum, tag, sha, dry_run=dry_run)
    verified_bytes = report_bytes(verified)
    if (
        report.name != "verification.json"
        or report.is_symlink()
        or report.read_bytes() != verified_bytes
    ):
        raise ValueError("verification report does not match the source and artifacts")
    body = notes.read_text(encoding="utf-8")
    if dry_run:
        print(f"dry-run: verified {tag} at {sha}; no GitHub calls")
        return

    digests = {
        archive.name: f"sha256:{verified['sha256']}",
        checksum.name: f"sha256:{verified['checksum_sha256']}",
        report.name: f"sha256:{hashlib.sha256(verified_bytes).hexdigest()}",
    }
    _check_tag(tag)
    release = _existing_release(tag)
    new_release = release is None
    if new_release:
        _check_tag(tag)
        release = _api(
            "POST",
            "releases",
            fields={
                "tag_name": tag,
                "target_commitish": sha,
                "draft": True,
                "prerelease": False,
                "name": title,
                "body": body,
            },
        )
    if (
        not isinstance(release, dict)
        or type(release.get("id")) is not int
        or release["id"] <= 0
    ):
        raise ValueError("invalid GitHub release identity")
    release_id = release["id"]
    if not new_release:
        _check_release(release, tag, sha, release_id, draft=False, digests=digests)
        _check_tag(tag)
        print(f"{tag} is already published with identical verified assets; no changes")
        return

    # Only the ID of a freshly created, empty draft may receive writes.
    _check_release(release, tag, sha, release_id, draft=True, digests={})
    endpoint = f"releases/{release_id}"
    for path in (archive, checksum, report):
        _api("POST", f"{endpoint}/assets", asset=path)
    _check_release(
        _api("GET", endpoint), tag, sha, release_id, draft=True, digests=digests
    )
    _check_tag(tag)
    _api("PATCH", endpoint, fields={"draft": False})
    _check_release(
        _api("GET", endpoint), tag, sha, release_id, draft=False, digests=digests
    )
    _check_tag(tag)
    print(f"Published and verified {tag} at {sha}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--title", required=True)
    parser.add_argument("--notes", type=Path, required=True)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--checksum", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)
    try:
        publish(**vars(args))
    except (
        ValueError,
        OSError,
        subprocess.CalledProcessError,
        http.client.HTTPException,
    ) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
