"""Installed application and rollback contracts, independent of the source cwd."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

from installer import entrypoint, gui_installer
from installer.component_installer import (
    ComponentDef,
    ComponentError,
    InstallService,
    install_components,
)
from scripts.ci._packaging_common import copy_include_dirs, copy_include_files


ROOT = Path(__file__).resolve().parents[1]


def _install(target: Path, cwd: Path) -> None:
    process = subprocess.run(
        [sys.executable, "-B", str(ROOT / "install.py")],
        input=f"{target}\n",
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=30,
        env={**os.environ, "PYTHONUTF8": "1", "PYTHONPATH": ""},
        encoding="utf-8",
    )
    assert process.returncode == 0, process.stderr


def test_source_install_runs_outside_checkout_and_preserves_updates(tmp_path):
    destination = tmp_path / "fresh install"
    _install(destination, tmp_path)
    record_path = destination / ".supermedicine/install-record.json"
    record = json.loads(record_path.read_text(encoding="utf-8"))
    own = set(record["payload_files"])
    assert {
        "cli_entry.py",
        "install.py",
        "gui_entry.py",
        "uninstall_entry.py",
        "permission/default_policy.yaml",
        "core/tui/opentui/main.ts",
        "core/tui/opentui/activity.ts",
        "package.json",
        "package-lock.json",
        "core/web/frontend/index.html",
        "core/web/frontend/app.js",
        "core/web/frontend/style.css",
        "core/web/frontend/records.js",
        "core/web/frontend/reader.js",
        "core/conversation.py",
        "core/logs/formatting.py",
        "core/web/conversation.py",
        "core/web/appearance.py",
        "core/web/reader_stream.py",
        "core/llm_output.py",
        "core/web/frontend/appearance.js",
        "core/web/frontend/context.js",
        "core/web/frontend/reader.css",
        "core/web/frontend/context.css",
        "core/web/frontend/records.css",
        "core/web/frontend/record-templates.json",
        "desktop/__main__.py",
        "installer/entrypoint.py",
        "plugins/rag/plugin.yaml",
        "README.zh-CN.md",
        "feature_manifest.json",
        "docs/manifest.yaml",
        "docs/guides/WEB.md",
        "docs/guides/INSTALL.md",
        "docs/references/rag/provider-interface.md",
    } <= own
    assert not any(
        {".git", "__pycache__", ".supermedicine", "node_modules", "workspaces"}
        & set(Path(name).parts)
        for name in own
    )
    assert all((destination / name).is_file() for name in own)
    result = subprocess.run(
        [sys.executable, "-B", "cli_entry.py", "status"],
        cwd=destination,
        env={
            **os.environ,
            "PYTHONUTF8": "1",
            "PYTHONPATH": "",
            "SM_PROJECT_ROOT": str(destination),
        },
        text=True,
        encoding="utf-8",
        capture_output=True,
        timeout=30,
    )
    assert result.returncode == 0, result.stderr
    assert "Harness OK" in result.stdout + result.stderr
    assert "RAG OK" in result.stdout + result.stderr
    for relative in (
        ".supermedicine/config.yaml",
        "workspaces/notes.txt",
        "cli/personal.md",
    ):
        (destination / relative).parent.mkdir(parents=True, exist_ok=True)
        (destination / relative).write_text("keep: unchanged", encoding="utf-8")
    (destination / "cli_entry.py").write_text("old version", encoding="utf-8")
    _install(destination, tmp_path)
    assert (destination / "cli_entry.py").read_bytes() == (
        ROOT / "cli_entry.py"
    ).read_bytes()
    for relative in (
        ".supermedicine/config.yaml",
        "workspaces/notes.txt",
        "cli/personal.md",
    ):
        assert (destination / relative).read_text(encoding="utf-8") == "keep: unchanged"
    updated = json.loads(record_path.read_text(encoding="utf-8"))
    assert updated["mode"] == "update"
    assert set(updated["payload_files"]) == own


def test_frozen_gui_uses_staged_release_and_copies_both_executables(
    tmp_path, monkeypatch
):
    bundle = tmp_path / "bundle"
    payload = bundle / "release_payload"
    payload.mkdir(parents=True)
    (bundle / "install.json").write_text("{}", encoding="utf-8")
    copy_include_files(ROOT, payload)
    copy_include_dirs(ROOT, payload)
    (payload / "dist").mkdir()
    (payload / "dist/SuperMedicine.exe").write_bytes(b"cli fixture")
    (payload / "SuperMedicineGUI.exe").write_bytes(b"gui fixture")
    monkeypatch.setattr(sys, "_MEIPASS", str(bundle), raising=False)
    monkeypatch.setattr(sys, "frozen", True, raising=False)
    manifest = gui_installer._find_install_json()
    assert manifest == payload / "install.json"
    service = gui_installer._service_for_manifest(manifest)
    destination = tmp_path / "installed"
    result = entrypoint.install_selected_payload(
        service, service.default_selection(), destination
    )
    assert result["status"] == "copied"
    assert (destination / "dist/SuperMedicine.exe").read_bytes() == b"cli fixture"
    assert (destination / "SuperMedicineGUI.exe").read_bytes() == b"gui fixture"
    assert (destination / "gui_entry.py").is_file()
    assert (destination / "core/tui/opentui/main.ts").is_file()
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path / "App Data"))
    assert Path(gui_installer._default_install_path()) == tmp_path / "App Data/SuperMedicine"
    custom = tmp_path / "程序 directory"
    assert gui_installer.main(["--install-dir", str(custom)]) == 0
    (custom / "workspaces").mkdir()
    note = custom / "workspaces/notes.txt"
    note.write_bytes(b"keep")
    (custom / "cli_entry.py").write_bytes(b"old")
    assert gui_installer.main(["--install-dir", str(custom)]) == 0
    assert (custom / "cli_entry.py").read_bytes() == (payload / "cli_entry.py").read_bytes()
    assert gui_installer.main(["--uninstall-dir", str(custom), "--yes"]) == 0
    assert note.read_bytes() == b"keep"
    assert not (custom / "dist/SuperMedicine.exe").exists()
    assert not (custom / "SuperMedicineGUI.exe").exists()
    assert not (custom / "cli_entry.py").exists()
    assert gui_installer.main(["--uninstall-dir", str(tmp_path), "--yes"]) == 1
    assert gui_installer.main(["--install-dir", "relative"]) == 2
    assert gui_installer.main(["--uninstall-dir", str(custom), "--purge-user-data"]) == 2
    (payload / "SuperMedicineGUI.exe").unlink()
    assert not gui_installer.installer_self_test()["ok"]


@pytest.mark.parametrize(
    "entry",
    [
        "../file",
        "/root/file",
        "C:/outside",
        ".supermedicine/config.yaml",
        "workspaces/",
    ],
)
def test_component_manifest_rejects_non_payload_paths(tmp_path, entry):
    with pytest.raises(ComponentError, match="Unsafe"):
        install_components(
            {"a": ComponentDef("a", "Test", files=(entry,))},
            ["a"],
            tmp_path / "out",
            tmp_path,
        )


def test_changed_target_is_not_claimed_while_staging_an_update(tmp_path, monkeypatch):
    import shutil

    target = tmp_path / "target"
    target.mkdir()
    (tmp_path / "app.txt").write_bytes(b"new")
    current = target / "app.txt"
    current.write_bytes(b"old")
    copy = shutil.copy2

    def concurrent_edit(src, dst):
        copy(src, dst)
        current.write_bytes(b"user edit")

    monkeypatch.setattr(shutil, "copy2", concurrent_edit)
    with pytest.raises(ComponentError, match="changed during install"):
        install_components(
            {"app": ComponentDef("app", "Test", files=("app.txt",))},
            ["app"], target, tmp_path, overwrite=True, owned={"app.txt"},
        )
    assert current.read_bytes() == b"user edit"


def test_metadata_failure_rolls_back_installed_and_new_files(tmp_path, monkeypatch):
    source = tmp_path / "source"
    destination = tmp_path / "installed"
    source.mkdir()
    (source / "a").write_bytes(b"first")
    service = InstallService(
        source / "install.json", source, {"a": ComponentDef("a", "Test", files=("a",))}
    )
    entrypoint.install_selected_payload(service, ["a"], destination)
    original = (destination / ".supermedicine/install-record.json").read_bytes()
    (source / "a").write_bytes(b"replacement")
    (source / "b").write_bytes(b"second")
    service = InstallService(
        source / "install.json",
        source,
        {"a": ComponentDef("a", "Test", files=("a", "b"))},
    )

    def fail(*args, **kwargs):
        raise OSError("simulated record failure")

    monkeypatch.setattr(entrypoint, "write_install_record", fail)
    with pytest.raises(OSError, match="simulated"):
        entrypoint.install_selected_payload(service, ["a"], destination)
    assert (destination / "a").read_bytes() == b"first"
    assert not (destination / "b").exists()
    assert (destination / ".supermedicine/install-record.json").read_bytes() == original


def test_failed_rollback_preserves_the_old_file_and_restores_other_files(tmp_path, monkeypatch):
    source, destination = tmp_path / "source", tmp_path / "installed"
    source.mkdir()
    destination.mkdir()
    for name in ("a", "b"):
        (source / name).write_bytes(b"new")
        (destination / name).write_bytes(b"old")
    replace = os.replace

    def fail_restore(src, dst):
        if Path(src).parent.name == "backup" and Path(dst).name == "b":
            raise PermissionError("locked file")
        return replace(src, dst)

    def record_failure(result):
        raise OSError("metadata unavailable")

    monkeypatch.setattr(os, "replace", fail_restore)
    with pytest.raises(OSError, match="metadata unavailable"):
        install_components(
            {"cli": ComponentDef("cli", "Test", files=("a", "b"))},
            ["cli"], destination, source, overwrite=True, on_copied=record_failure,
        )
    assert (destination / "a").read_bytes() == b"old"
    assert next(destination.glob(".sm-install-*/backup/b")).read_bytes() == b"old"


def test_config_link_and_unowned_files_are_never_followed_or_replaced(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    (source / "entry.py").write_text("payload", encoding="utf-8")
    service = InstallService(
        source / "install.json",
        source,
        {"x": ComponentDef("x", "Test", files=("entry.py",))},
    )
    destination = tmp_path / "dest"
    destination.mkdir()
    (destination / "entry.py").write_text("mine", encoding="utf-8")
    with pytest.raises(ComponentError, match="Unmanaged"):
        entrypoint.install_selected_payload(service, ["x"], destination)
    assert (destination / "entry.py").read_text(encoding="utf-8") == "mine"
    outside = tmp_path / "outside"
    outside.mkdir()
    try:
        (destination / ".supermedicine").symlink_to(outside, target_is_directory=True)
    except OSError:
        pytest.skip("Creating symlinks is unavailable")
    with pytest.raises(ComponentError, match="Unsafe"):
        entrypoint.install_selected_payload(service, ["x"], destination)
    assert list(outside.iterdir()) == []


def test_scripted_init_failure_keeps_existing_research_tree_and_config(
    tmp_path, monkeypatch
):
    data = tmp_path / ".supermedicine"
    data.mkdir()
    (data / "config.yaml").write_bytes(b"custom: retained\n")
    (data / "database").write_bytes(b"independent data")

    def fail(*args, **kwargs):
        raise OSError("simulated record failure")

    monkeypatch.setattr(entrypoint, "write_install_record", fail)
    with pytest.raises(OSError, match="simulated"):
        entrypoint.init_config(
            tmp_path,
            provider="openai",
            base_url="https://example.test/v1",
            model="local",
            api_key="test",
        )
    assert (data / "config.yaml").read_bytes() == b"custom: retained\n"
    assert (data / "database").read_bytes() == b"independent data"
    assert not (data / "policies/default.yaml").exists()


def test_dry_run_or_skipped_files_are_never_claimed():
    artifacts = entrypoint._install_record_artifacts_from_results(
        payload_result={"status": "dry-run", "payload_files": ["cli_entry.py"]},
        exe_result={"status": "skipped", "target_path": "SuperMedicine.exe"},
        gui_exe_result={"status": "dry-run", "target_path": "SuperMedicineGUI.exe"},
    )
    assert "payload_files" not in artifacts
    assert "binaries" not in artifacts


def test_partial_upgrade_retains_inventory_and_skips_identical_bytes(tmp_path):
    from uninstall_entry import uninstall

    source = tmp_path / "source"
    source.mkdir()
    target = tmp_path / "installed"
    for name in ("a", "b"):
        (source / name).write_bytes(b"payload")
    service = InstallService(
        source / "install.json", source,
        {key: ComponentDef(key, key, files=(key,)) for key in ("a", "b")},
    )
    entrypoint.install_selected_payload(service, ["a", "b"], target)
    result = entrypoint.install_selected_payload(service, ["a"], target)
    assert result["unchanged_count"] == 1 and result["changed_count"] == 0
    # Equal length and mtime must not hide changed content.
    before = (target / "b").stat()
    (target / "b").write_bytes(b"changed")
    os.utime(target / "b", ns=(before.st_atime_ns, before.st_mtime_ns))
    result = entrypoint.install_selected_payload(service, ["b"], target)
    assert result["changed_count"] == 1 and (target / "b").read_bytes() == b"payload"
    entrypoint.write_install_record(target, artifacts={"binaries": ["separate.exe"]})
    assert sorted(uninstall(target, yes=True)["removed"]) == ["a", "b"]
    (target / "a").write_bytes(b"personal")
    assert uninstall(target, yes=True)["removed"] == []
    with pytest.raises(ComponentError, match="Unmanaged"):
        entrypoint.install_selected_payload(service, ["a"], target)


def test_failed_desktop_update_does_not_truncate_the_installed_app(tmp_path, monkeypatch):
    from installer import exe_release

    desktop = tmp_path / "desktop"
    desktop.mkdir()
    source = tmp_path / "SuperMedicine.exe"
    source.write_bytes(b"new version")
    target = desktop / source.name
    target.write_bytes(b"working version")

    def interrupted_copy(source, output):
        output.write_bytes(b"partial")
        raise OSError("interrupted")

    monkeypatch.setattr(exe_release.shutil, "copy2", interrupted_copy)
    with pytest.raises(OSError, match="interrupted"):
        exe_release.release_exe_to_desktop(exe_path=source, desktop_dir=desktop, overwrite=True)
    assert target.read_bytes() == b"working version"
    assert list(desktop.iterdir()) == [target]


def test_legacy_local_inventory_survives_record_update_without_reviving_retired_files(tmp_path):
    target = tmp_path / "installed"
    record = target / ".supermedicine/install-record.json"
    record.parent.mkdir(parents=True)
    original = {
        "name": "supermedicine", "install_dir": str(target.resolve()),
        "artifacts": {"payload_files": ["old.py"], "installed_components": ["cli"]},
    }
    record.write_text(json.dumps(original), encoding="utf-8")
    upgraded = entrypoint.write_install_record(target, artifacts={"payload_files": ["new.py"]})
    assert upgraded["payload_files"] == ["old.py", "new.py"]
    assert upgraded["installed_components"] == ["cli"]
    record.write_text(json.dumps({**original, "payload_files": []}), encoding="utf-8")
    assert entrypoint.write_install_record(target)["payload_files"] == []
