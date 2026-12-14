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
        "package.json",
        "package-lock.json",
        "core/web/frontend/index.html",
        "desktop/__main__.py",
        "installer/entrypoint.py",
        "plugins/rag/plugin.yaml",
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
