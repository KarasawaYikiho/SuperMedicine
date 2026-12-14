from __future__ import annotations

import hashlib
import json
import subprocess
import zipfile
from pathlib import Path

import pytest

from scripts.ci import (
    generate_release_notes,
    publish_release,
    validate_release_tag,
)
from scripts.ci import verify_release_artifacts as verifier
from scripts.ci.release_version import release_names


def test_release_toml_readers_support_python_310():
    root = validate_release_tag.REPOSITORY_ROOT
    for relative in (
        "scripts/ci/validate_release_tag.py",
        "scripts/ci/build_release_zip.py",
    ):
        source = (root / relative).read_text(encoding="utf-8")
        assert "except ModuleNotFoundError" in source
        assert "import tomli as tomllib" in source


def test_release_names_match_historical_github_release_format():
    assert release_names("0.5.0b0") == (
        "Beta0.5.0",
        "Beta 0.5.0",
        "SuperMedicine.Beta0.5.0.zip",
    )


def _completed(
    args: tuple[str, ...],
    *,
    returncode: int = 0,
    stdout: str = "",
) -> subprocess.CompletedProcess[str]:
    return subprocess.CompletedProcess(args, returncode, stdout=stdout, stderr="")


def test_read_only_build_uses_expected_version_and_exact_source_sha(monkeypatch):
    source_sha = "a" * 40
    calls: list[tuple[str, ...]] = []

    monkeypatch.setattr(validate_release_tag, "package_version", lambda: "0.5.0b0")

    def fake_run(*command: str, check: bool = True):
        calls.append(command)
        assert check is True
        assert command == ("git", "rev-parse", "HEAD")
        return _completed(command, stdout=f"{source_sha}\n")

    monkeypatch.setattr(validate_release_tag, "_run", fake_run)

    result = validate_release_tag.validate(
        "master",
        source_sha,
        dry_run=True,
        allow_non_tag=True,
    )

    assert result == {
        "release_label": "Beta0.5.0",
        "release_title": "Beta 0.5.0",
        "archive_name": "SuperMedicine.Beta0.5.0.zip",
        "source_sha": source_sha,
    }
    assert calls == [("git", "rev-parse", "HEAD")]


def test_release_validation_rejects_wrong_checked_out_commit(monkeypatch):
    monkeypatch.setattr(validate_release_tag, "package_version", lambda: "0.5.0b0")
    monkeypatch.setattr(
        validate_release_tag,
        "_run",
        lambda *command, check=True: _completed(command, stdout=f"{'b' * 40}\n"),
    )

    with pytest.raises(ValueError, match="does not match source commit"):
        validate_release_tag.validate(
            "master",
            "a" * 40,
            dry_run=True,
            allow_non_tag=True,
        )


TAG = "Beta0.5.0"
ROOT = "SuperMedicine v0.5.0b0"


@pytest.fixture
def checkout(tmp_path, monkeypatch):
    """Make local test tags only in a disposable, network-free repository."""
    monkeypatch.setattr(validate_release_tag, "REPOSITORY_ROOT", tmp_path)
    monkeypatch.setattr(publish_release, "_REPO_ROOT", tmp_path)
    (tmp_path / "pyproject.toml").write_text(
        '[project]\nversion="0.5.0b0"\n', encoding="utf-8"
    )

    def git(*args):
        return subprocess.check_output(
            [
                "git",
                "-c",
                "user.name=Release Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "tag.gpgSign=false",
                *args,
            ],
            cwd=tmp_path,
            text=True,
        ).strip()

    git("init", "-q")
    git("add", "pyproject.toml")
    git("commit", "-qm", "Test release")
    return git


def test_only_dry_run_can_skip_tag_validation(checkout):
    sha = checkout("rev-parse", "HEAD")
    with pytest.raises(ValueError, match="only permitted for dry-run"):
        validate_release_tag.validate("master", sha, dry_run=False, allow_non_tag=True)
    with pytest.raises(ValueError, match="must equal"):
        validate_release_tag.validate(
            "Beta0.6.0", sha, dry_run=False, allow_non_tag=False
        )
    checkout("branch", TAG)
    with pytest.raises(ValueError, match="missing or invalid tag"):
        validate_release_tag.validate(TAG, sha, dry_run=False, allow_non_tag=False)
    checkout("tag", TAG)
    assert (
        validate_release_tag.validate(TAG, sha, dry_run=False, allow_non_tag=False)[
            "source_sha"
        ]
        == sha
    )
    checkout("commit", "--allow-empty", "-qm", "Next version")
    with pytest.raises(ValueError, match="tag commit"):
        validate_release_tag.validate(
            TAG, checkout("rev-parse", "HEAD"), dry_run=False, allow_non_tag=False
        )


def _checksum(archive: Path, checksum: Path):
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    checksum.write_bytes(f"{digest}  {archive.name}\r\n".encode("ascii"))


@pytest.fixture
def inputs(tmp_path, checkout):
    checkout("tag", "-a", TAG, "-m", "Annotated release")
    sha = checkout("rev-parse", "HEAD")
    notes = tmp_path / "notes.md"
    archive = tmp_path / f"SuperMedicine.{TAG}.zip"
    checksum = tmp_path / f"{archive.name}.sha256"
    report = tmp_path / "verification.json"
    notes.write_text("notes", encoding="utf-8")
    with zipfile.ZipFile(archive, "w") as bundle:
        for name in sorted(verifier.REQUIRED_MEMBERS):
            bundle.writestr(f"{ROOT}/{name}", b"fixture")
    _checksum(archive, checksum)
    assert (
        verifier.main(
            [
                "--tag",
                TAG,
                "--sha",
                sha,
                "--archive",
                str(archive),
                "--checksum",
                str(checksum),
                "--report",
                str(report),
            ]
        )
        == 0
    )
    return {
        "tag": TAG,
        "title": "Beta 0.5.0",
        "sha": sha,
        "notes": notes,
        "archive": archive,
        "checksum": checksum,
        "report": report,
        "dry_run": False,
    }


def test_dry_run_is_completely_offline(inputs, monkeypatch):
    monkeypatch.setattr(
        publish_release, "_api", lambda *_a, **_kw: pytest.fail("network call")
    )
    inputs["dry_run"] = True
    publish_release.publish(**inputs)
    report = json.loads(inputs["report"].read_bytes())
    assert report["source_sha"] == inputs["sha"]
    assert report["tag"] == TAG
    assert report["sha256"] == verifier.sha256(inputs["archive"])
    assert report["checksum_sha256"] == verifier.sha256(inputs["checksum"])


@pytest.mark.parametrize(
    "tampered", ["archive", "checksum", "wrong-name", "report", "repacked"]
)
def test_changed_local_input_blocks_before_network(inputs, monkeypatch, tampered):
    monkeypatch.setattr(
        publish_release, "_api", lambda *_a, **_kw: pytest.fail("network call")
    )
    if tampered == "wrong-name":
        inputs["checksum"].write_text(
            f"{verifier.sha256(inputs['archive'])}  wrong.zip\n"
        )
    elif tampered == "repacked":
        with zipfile.ZipFile(inputs["archive"], "a") as bundle:
            bundle.writestr(f"{ROOT}/new.txt", b"added after verification")
        _checksum(inputs["archive"], inputs["checksum"])
    else:
        inputs[tampered].write_bytes(b"")
    with pytest.raises(ValueError):
        publish_release.publish(**inputs)


@pytest.mark.parametrize(
    "member",
    ["outside", "other/root", f"{ROOT}/../escape", f"{ROOT}/a\\b", f"{ROOT}/a\x00b"],
)
def test_wrong_or_unsafe_archive_layout_is_rejected(inputs, member):
    with zipfile.ZipFile(inputs["archive"], "a") as bundle:
        # Constructor normalization otherwise turns a backslash into "/" on
        # Windows before the supposed malformed archive reaches the verifier.
        entry = zipfile.ZipInfo()
        entry.filename = member
        bundle.writestr(entry, b"fixture")
    with zipfile.ZipFile(inputs["archive"]) as bundle:
        assert bundle.infolist()[-1].orig_filename == member
    _checksum(inputs["archive"], inputs["checksum"])
    with pytest.raises(ValueError, match="invalid release archive member"):
        verifier.verify(inputs["archive"], inputs["checksum"])


class FakeGitHub:
    """Model GitHub's release state and retain a separate audit of mutations."""

    def __init__(self, checkout):
        self.oid = checkout("rev-parse", f"refs/tags/{TAG}")
        self.release = None
        self.writes = []

    def __call__(self, method, path, *, fields=None, asset=None):
        if method != "GET":
            self.writes.append((method, path))
        if path == f"git/ref/tags/{TAG}":
            return {"ref": f"refs/tags/{TAG}", "object": {"sha": self.oid}}
        if path == "releases?per_page=100&page=1":
            return [] if self.release is None else [self.release]
        if path == "releases" and method == "POST":
            assert self.release is None and fields["draft"] is True
            self.release = dict(fields, id=42, assets=[])
        elif path == "releases/42/assets" and method == "POST":
            assert self.release["draft"] and asset.is_file()
            self.release["assets"].append(
                {
                    "name": asset.name,
                    "state": "uploaded",
                    "digest": f"sha256:{hashlib.sha256(asset.read_bytes()).hexdigest()}",
                }
            )
        elif path == "releases/42" and method == "PATCH":
            assert self.release["draft"] and fields == {"draft": False}
            self.release.update(fields)
        else:
            assert path == "releases/42" and method == "GET"
        return self.release


@pytest.fixture
def github(checkout, monkeypatch):
    api = FakeGitHub(checkout)
    monkeypatch.setattr(publish_release, "_api", api)
    return api


def test_new_draft_uploads_exact_verified_assets_and_retry_is_read_only(inputs, github):
    publish_release.publish(**inputs)
    assert github.writes == [
        ("POST", "releases"),
        *[("POST", "releases/42/assets")] * 3,
        ("PATCH", "releases/42"),
    ]
    assert {a["name"] for a in github.release["assets"]} == {
        inputs[key].name for key in ("archive", "checksum", "report")
    }
    assert github.release["draft"] is False
    github.writes.clear()
    publish_release.publish(**inputs)
    assert not github.writes


@pytest.mark.parametrize(
    "conflict",
    [
        "tag",
        "sha",
        "draft",
        "extra",
        "missing",
        "archive",
        "checksum",
        "report",
        "no-digest",
    ],
)
def test_existing_release_conflicts_are_never_modified(inputs, github, conflict):
    publish_release.publish(**inputs)
    github.writes.clear()
    assets = github.release["assets"]
    if conflict == "tag":
        github.oid = "b" * 40
    elif conflict == "sha":
        github.release["target_commitish"] = "b" * 40
    elif conflict == "draft":
        github.release["draft"] = True
    elif conflict == "extra":
        assets.append(dict(assets[0]))
    elif conflict == "missing":
        assets.pop()
    elif conflict == "no-digest":
        assets[0].pop("digest")
    else:
        next(a for a in assets if a["name"] == inputs[conflict].name)["digest"] = (
            "sha256:bad"
        )
    with pytest.raises(ValueError):
        publish_release.publish(**inputs)
    assert not github.writes


@pytest.mark.parametrize(
    "failure", ["http", "malformed", "upload", "moved", "not-published"]
)
def test_remote_errors_do_not_produce_false_success(
    inputs, github, monkeypatch, failure
):
    def api(method, path, **kwargs):
        if path.startswith("releases?"):
            if failure == "http":
                raise ValueError("GitHub HTTP 403")
            if failure == "malformed":
                return {"error": "not found"}
        result = github(method, path, **kwargs)
        if path.endswith("/assets"):
            if failure == "upload":
                github.release["assets"][-1]["digest"] = None
            if failure == "moved":
                github.oid = "b" * 40
        if method == "PATCH" and failure == "not-published":
            github.release["draft"] = True
        return result

    monkeypatch.setattr(publish_release, "_api", api)
    with pytest.raises(ValueError):
        publish_release.publish(**inputs)
    if failure in {"http", "malformed"}:
        assert github.writes == []
    elif failure != "not-published":
        assert github.release["draft"]
        assert not any(method == "PATCH" for method, _ in github.writes)


def test_notes_use_only_tags_merged_into_the_requested_commit(
    checkout, monkeypatch, tmp_path
):
    monkeypatch.setattr(generate_release_notes, "REPOSITORY_ROOT", tmp_path)
    checkout("tag", "Beta0.4.0")
    checkout("commit", "--allow-empty", "-qm", "Included change")
    checkout("tag", TAG)
    checkout("commit", "--allow-empty", "-qm", "Future change")
    checkout("tag", "Beta0.6.0")
    checkout("branch", TAG)
    notes = generate_release_notes.release_notes(TAG)
    assert "Included change" in notes
    assert "Future change" not in notes and "Test release" not in notes


def test_release_search_includes_drafts_on_later_pages(monkeypatch):
    draft = {"tag_name": TAG, "draft": True}
    pages = [[{"tag_name": f"Other-{n}"} for n in range(100)], [draft]]
    calls = []

    def api(method, path):
        assert method == "GET"
        calls.append(path)
        return pages.pop(0)

    monkeypatch.setattr(publish_release, "_api", api)
    assert publish_release._existing_release(TAG) == draft
    assert calls == ["releases?per_page=100&page=1", "releases?per_page=100&page=2"]


@pytest.mark.parametrize("status", [201, 301, 403, 404, 422, 500])
def test_upload_is_streamed_to_fixed_host_and_http_errors_stop(
    monkeypatch, tmp_path, status
):
    monkeypatch.setenv("GITHUB_REPOSITORY", "owner/repo")
    monkeypatch.setenv("GH_TOKEN", "offline-test-only")
    archive = tmp_path / "archive.zip"
    archive.write_bytes(b"fixture")
    closed = []

    class Connection:
        def __init__(self, host, timeout):
            assert host == "uploads.github.com" and timeout > 0

        def request(self, method, path, body, headers):
            assert (
                method == "POST"
                and path == "/repos/owner/repo/releases/42/assets?name=archive.zip"
            )
            assert headers["Content-Length"] == str(archive.stat().st_size)
            assert headers["Authorization"] == "Bearer offline-test-only"
            assert body.read() == archive.read_bytes()

        def getresponse(self):
            self.status = status
            return self

        def read(self):
            return b'{"id": 123}'

        def close(self):
            closed.append(True)

    monkeypatch.setattr(publish_release.http.client, "HTTPSConnection", Connection)
    if status == 201:
        assert publish_release._api("POST", "releases/42/assets", asset=archive) == {
            "id": 123
        }
    else:
        with pytest.raises(ValueError, match=f"HTTP {status}"):
            publish_release._api("POST", "releases/42/assets", asset=archive)
    assert closed == [True]
