"""Safety regression tests. All files are synthetic and isolated under tmp_path."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import uninstall_entry as entry
from installer import entrypoint as installer


def _put(root: Path, relative: str, text: str = "fixture") -> Path:
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def _record(root: Path, **fields) -> None:
    _put(root, entry.INSTALL_RECORD, json.dumps(fields))


def _run_cli(root: Path, monkeypatch, *args: str) -> int:
    monkeypatch.setattr(
        "sys.argv", ["uninstall_entry.py", "--project-dir", str(root), *args]
    )
    return entry.main()


@pytest.mark.parametrize("record_kind", ["missing", "malformed", "legacy", "current"])
def test_default_preserves_research_and_runtime_even_without_new_inventory(
    tmp_path, record_kind
):
    paths = [
        "workspaces/study/papers/originals/article.pdf",
        "workspaces/study/notes/review.md",
        "workspaces/study/outputs/figure.png",
        "workspaces/study/.supermedicine/rag/local/db.sqlite",
        ".supermedicine/checkpoints/task/status.json",
        ".supermedicine/rag/local/index",
        ".supermedicine/sessions/chat.json",
        ".supermedicine/policies/audit.jsonl",
        ".supermedicine/config.yaml",
    ]
    files = [_put(tmp_path, path) for path in paths]
    if record_kind == "malformed":
        _put(tmp_path, entry.INSTALL_RECORD, "{invalid")
    elif record_kind == "legacy":
        _record(
            tmp_path,
            created_paths=["workspaces", *paths],
            user_data_paths=[".supermedicine"],
        )
    elif record_kind == "current":
        artifacts = installer._install_record_artifacts_from_results()
        assert set(artifacts["user_data_paths"]) == {".supermedicine", "workspaces"}
        installer.write_install_record(tmp_path, artifacts=artifacts, mode="init")

    result = entry.uninstall(tmp_path, yes=True, explicit_targets=paths)

    assert result["removed"] == []
    assert all(file.read_text(encoding="utf-8") == "fixture" for file in files)


def test_custom_roots_protect_both_ancestors_and_descendants_but_not_siblings(tmp_path):
    protected = _put(tmp_path, "tools/research/data/history.db")
    sibling = _put(tmp_path, "tools/research/app.py")
    auxiliary = _put(tmp_path, "aux/reports/summary.md")
    _record(
        tmp_path,
        created_paths=["tools", "tools/research/data", "aux"],
        payload_files=["tools/research/app.py", "tools/research/data/history.db"],
        platforms={"local": {"data_dirs": [{"path": "tools/research/data"}]}},
    )
    _put(
        tmp_path,
        "install.json",
        json.dumps(
            {
                "uninstall": {
                    "preserve_paths": ["aux/reports"],
                    "config_dirs": ["tools/research", "aux/reports/summary.md"],
                }
            }
        ),
    )
    targets = ["tools", "tools/research/data/history.db", "aux/reports"]
    preview = entry.uninstall(tmp_path, dry_run=True, explicit_targets=targets)
    assert [item["path"] for item in preview["planned"]] == ["tools/research/app.py"]
    assert sibling.exists()
    result = entry.uninstall(tmp_path, force=True, explicit_targets=targets)
    assert result["removed"] == ["tools/research/app.py"]
    assert protected.is_file() and auxiliary.is_file()
    assert not sibling.exists()


@pytest.mark.parametrize(
    "args", [(), ("--purge-user-data",), ("--purge-user-data", "--force")]
)
def test_unconfirmed_cli_aborts_before_any_side_effect(tmp_path, monkeypatch, args):
    target = _put(tmp_path, "bin/tool")
    notes = _put(tmp_path, "workspaces/project/notes/data.md")
    _record(
        tmp_path, binaries=["bin/tool"], environment_variables=["SM_TEST_UNINSTALL"]
    )
    monkeypatch.setattr(
        entry,
        "_cleanup_process_environment",
        lambda *a, **kw: pytest.fail("cleanup started"),
    )
    monkeypatch.setattr(
        "builtins.input", lambda prompt: (_ for _ in ()).throw(EOFError())
    )
    assert _run_cli(tmp_path, monkeypatch, *args) == 1
    assert target.is_file() and notes.is_file()


def test_normal_confirmation_marker_cannot_authorize_purge(tmp_path, monkeypatch):
    data = _put(tmp_path, ".supermedicine/sessions/session.json")
    monkeypatch.setattr("builtins.input", lambda prompt: "supermedicine")
    assert _run_cli(tmp_path, monkeypatch, "--purge-user-data") == 1
    assert data.exists()


@pytest.mark.parametrize(
    "flags", [("--yes",), ("--force",), ("--preserve-user-data", "--yes")]
)
def test_noninteractive_normal_uninstall_is_not_a_purge(tmp_path, monkeypatch, flags):
    data = _put(tmp_path, "workspaces/project/notes/data.md")
    target = _put(tmp_path, "bin/app")
    _record(tmp_path, binaries=["bin/app"])
    monkeypatch.setattr(
        "builtins.input", lambda prompt: pytest.fail("unexpected prompt")
    )
    assert _run_cli(tmp_path, monkeypatch, *flags) == 0
    assert data.exists() and not target.exists()


@pytest.mark.parametrize(
    "flags", [("--purge-user-data", "--yes"), ("--remove-user-data",)]
)
def test_confirmed_purge_matches_preview_and_stays_in_project(
    tmp_path, monkeypatch, flags
):
    root = tmp_path / "project"
    outside = _put(tmp_path, "unrelated.txt")
    research = _put(root, "workspaces/project/notes/data.md")
    cache = _put(root, ".supermedicine/rag/index")
    custom = _put(root, "custom/analysis.txt")
    neighbor = _put(root, "keep.txt")
    _record(root, user_data_paths=["custom", "../unrelated.txt", "."])
    preview = entry.uninstall(root, dry_run=True, preserve_user_data=False)
    assert {item["path"] for item in preview["planned"]} == {
        "workspaces",
        ".supermedicine",
        "custom",
    }
    assert all(path.exists() for path in (research, cache, custom))
    if "--yes" in flags:
        monkeypatch.setattr(
            "builtins.input", lambda prompt: pytest.fail("unexpected prompt")
        )
    else:
        monkeypatch.setattr("builtins.input", lambda prompt: "purge supermedicine")
    assert _run_cli(root, monkeypatch, *flags) == 0
    assert not any(path.exists() for path in (research, cache, custom))
    assert outside.exists() and neighbor.exists()


@pytest.mark.parametrize("extra", ["--preserve-user-data", "--components=cli"])
def test_conflicting_purge_flags_are_rejected(tmp_path, monkeypatch, extra):
    with pytest.raises(SystemExit) as exc:
        _run_cli(tmp_path, monkeypatch, extra, "--purge-user-data", "--yes")
    assert exc.value.code == 2


def test_installer_reinstall_rejects_unconfirmed_purge(tmp_path, monkeypatch):
    config = _put(tmp_path, ".supermedicine/config.yaml", "project_name: supermedicine")
    data = _put(tmp_path, "workspaces/demo/notes/data.md")
    monkeypatch.chdir(tmp_path)
    with pytest.raises(SystemExit, match="--yes"):
        installer.main(["--init", "--if-installed", "uninstall", "--remove-user-data"])
    assert config.exists() and data.exists()


def test_component_inventory_protects_untracked_files_and_other_components(tmp_path):
    cli = _put(tmp_path, "cli/program.py")
    note = _put(tmp_path, "cli/notes.md")
    web = _put(tmp_path, "web/main.js")
    other = _put(tmp_path, "bin/other")
    _put(
        tmp_path,
        "install.json",
        json.dumps(
            {
                "components": {
                    "cli": {"files": ["cli/"]},
                    "web": {"files": ["web/"]},
                }
            }
        ),
    )
    _record(
        tmp_path,
        payload_files=["cli/program.py", "web/main.js"],
        installed_components=["cli", "web"],
        binaries=["bin/other"],
    )
    result = entry.uninstall(tmp_path, components=["cli"], yes=True)
    assert result["removed"] == ["cli/program.py"]
    assert not cli.exists()
    assert note.exists() and web.exists() and other.exists()


def test_component_removal_keeps_manifest_and_ownership_until_locked_files_can_be_retried(tmp_path, monkeypatch):
    exe = _put(tmp_path, "dist/SuperMedicine.exe")
    note = _put(tmp_path, "core/web/main.js")
    manifest = _put(tmp_path, "install.json", json.dumps({"components": {
        "cli": {"files": ["install.json", "core/"]}, "web": {"files": ["core/web/"]},
    }}))
    _record(tmp_path, name="supermedicine", installed_components=["cli", "web"],
            payload_files=["install.json", "dist/SuperMedicine.exe", "core/web/main.js"])
    with monkeypatch.context() as patch:
        def busy(path):
            assert path == exe
            raise PermissionError("file is locked")

        patch.setattr(entry, "_delete_path", busy)
        result = entry.uninstall(tmp_path, components=["cli"], yes=True)
    assert manifest.exists() and note.exists() and result["status"] == "removed-with-residuals"
    result = entry.uninstall(tmp_path, components=["cli", "web"], yes=True)
    assert result["status"] == "removed" and not any(p.exists() for p in [exe, note, manifest])


def test_root_payload_does_not_authorize_unrelated_bytecode_removal(tmp_path):
    _put(tmp_path, "app.py")
    app_cache = _put(tmp_path, "__pycache__/app.cpython-312.pyc")
    other_cache = _put(tmp_path, "__pycache__/other.cpython-312.pyc")
    nested_cache = _put(tmp_path, "research/__pycache__/notes.cpython-312.pyc")
    _record(tmp_path, payload_files=["app.py"])
    entry.uninstall(tmp_path, yes=True)
    assert not app_cache.exists()
    assert other_cache.is_file() and nested_cache.is_file()


def test_component_uninstall_checks_reverse_dependencies_and_retires_missing_files(tmp_path):
    cli = _put(tmp_path, "core/app.py")
    web = _put(tmp_path, "core/web/main.js")
    manifest = _put(tmp_path, "install.json", json.dumps({"components": {
        "cli": {"files": ["install.json", "core/"]},
        "web": {"files": ["core/web/"], "dependencies": ["cli"]},
    }}))
    inventory = dict(installed_components=["cli", "web"], payload_files=[
        "install.json", "core/app.py", "core/web/main.js", "core/web/absent.js",
    ])
    _record(tmp_path, name="supermedicine", artifacts=inventory, **inventory)
    for selection in ([], ["web", "unknown"]):
        assert entry.uninstall(tmp_path, components=selection, yes=True)["status"] == "blocked"
    assert entry.uninstall(tmp_path, components=["cli"], yes=True)["status"] == "blocked"
    assert all(p.exists() for p in (cli, web, manifest))
    record = tmp_path / entry.INSTALL_RECORD
    before = record.read_bytes()
    entry.uninstall(tmp_path, components=["web"], dry_run=True)
    assert record.read_bytes() == before
    result = entry.uninstall(tmp_path, components=iter(["web"]), yes=True)
    assert result["removed"] == ["core/web/main.js"]
    after = json.loads(record.read_text(encoding="utf-8"))
    for source in (after, after["artifacts"]):
        assert source["installed_components"] == ["cli"]
        assert set(source["payload_files"]) == {"install.json", "core/app.py"}
    note = _put(tmp_path, "core/web/absent.js")
    entry.uninstall(tmp_path, yes=True)
    assert note.exists() and not cli.exists() and not manifest.exists()


def test_shared_file_and_manifest_live_until_final_component_is_removed(tmp_path):
    files = ["install.json", "shared.py", "a.py", "b.py"]
    for path in files[1:]:
        _put(tmp_path, path)
    _put(tmp_path, "install.json", json.dumps({"components": {
        "a": {"files": ["install.json", "a.py", "shared.py"]},
        "b": {"files": ["b.py", "shared.py"]},
    }}))
    _record(tmp_path, name="supermedicine", installed_components=["a", "b"], payload_files=files)
    assert entry.uninstall(tmp_path, components=["a"], yes=True)["removed"] == ["a.py"]
    result = entry.uninstall(tmp_path, components=["b"], yes=True)
    assert set(result["removed"]) == {"install.json", "shared.py", "b.py"}


@pytest.mark.parametrize("preserve", [True, False])
def test_uninstall_does_not_follow_directory_link(tmp_path, preserve):
    real = _put(tmp_path, "unrelated/notes.md")
    try:
        (tmp_path / "workspaces").symlink_to(real.parent, target_is_directory=True)
    except (NotImplementedError, OSError):
        pytest.skip("directory symlinks not available")
    _record(tmp_path, created_paths=["workspaces/notes.md"])
    result = entry.uninstall(tmp_path, yes=True, preserve_user_data=preserve)
    assert "unrelated" not in result["removed"]
    assert real.read_text(encoding="utf-8") == "fixture"


def test_purge_does_not_treat_unrelated_workspaces_directory_as_owned(tmp_path):
    file = _put(tmp_path, "workspaces/personal/notes.md")
    result = entry.uninstall(tmp_path, yes=True, preserve_user_data=False)
    assert result["removed"] == []
    assert file.exists()


@pytest.mark.parametrize("flag", ["force", "yes", "dry_run", "preserve_user_data"])
def test_non_boolean_flags_cannot_confirm_uninstall(tmp_path, flag):
    note = _put(tmp_path, "owned.txt")
    _record(tmp_path, payload_files=["owned.txt"])
    with pytest.raises(TypeError):
        entry.uninstall(tmp_path, **{flag: "false"})
    assert note.exists()


def test_uninstall_does_not_claim_inventory_from_another_directory(tmp_path):
    note = _put(tmp_path, "README.md")
    _record(tmp_path, name="supermedicine", install_dir=str(tmp_path / "other"),
            payload_files=["README.md"], binaries=["README.md"])
    assert entry.uninstall(tmp_path, yes=True)["removed"] == []
    assert note.is_file()


def test_foreign_inventory_keeps_legacy_data_protection(tmp_path):
    note = _put(tmp_path, "custom/notes/a.txt")
    _record(tmp_path, install_dir=str(tmp_path / "old"), artifacts={"user_data_paths": ["custom/notes"]})
    _put(tmp_path, "install.json", json.dumps({"uninstall": {"created_paths": ["custom"]}}))
    assert entry.uninstall(tmp_path, yes=True)["removed"] == []
    assert note.is_file()


def test_replaced_binary_directory_preserves_data_and_retry_manifest(tmp_path):
    note = _put(tmp_path, "app.exe/notes.txt")
    manifest = _put(tmp_path, "install.json", "{}")
    _record(tmp_path, name="supermedicine", payload_files=["install.json"], binaries=["app.exe"])
    result = entry.uninstall(tmp_path, yes=True)
    assert result["status"] == "removed-with-residuals"
    assert note.is_file() and manifest.is_file()
    assert "manifest-retained-for-retry" in result["skipped"]


def test_historical_metadata_extends_protection_without_authorizing_deletion(tmp_path):
    file = _put(tmp_path, "custom/data/notes.md")
    _record(tmp_path, artifacts={"user_data_paths": ["custom/data"]})
    result = entry.uninstall(
        tmp_path, yes=True, explicit_targets=["custom", "custom/data/notes.md"]
    )
    assert result["removed"] == []
    preview = entry.uninstall(tmp_path, dry_run=True, preserve_user_data=False)
    assert [item["path"] for item in preview["planned"]] == [".supermedicine"]
    assert file.exists()


def test_payload_replaced_with_directory_after_preview_is_not_recursively_deleted(
    tmp_path, monkeypatch
):
    payload = _put(tmp_path, "program.py")
    _record(tmp_path, payload_files=["program.py"])

    def confirm(prompt):
        payload.rename(tmp_path / "old-program.py")
        _put(tmp_path, "program.py/notes.md")
        return "supermedicine"

    monkeypatch.setattr("builtins.input", confirm)
    result = entry.uninstall(tmp_path)
    assert result["status"] == "removed-with-residuals"
    assert (payload / "notes.md").is_file()
