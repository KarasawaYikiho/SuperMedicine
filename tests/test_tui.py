"""Python launcher contracts for the OpenTUI-only terminal interface."""

from __future__ import annotations

import importlib
import sys
from pathlib import Path

import pytest

from core.tui.app import TUIStatus, _project_root, launch_tui, main
from core.tui.opentui_runtime import OpenTUIRuntimeError, runtime_info


def test_dry_run_reports_the_pinned_opentui_runtime(tmp_path, capsys):
    status = launch_tui(dry_run=True, project_root=tmp_path)

    assert status == TUIStatus(
        title=status.title,
        message=status.message,
        labels=status.labels,
        interactive=False,
    )
    assert status.runtime_name == "@opentui/core"
    assert status.runtime_version == runtime_info().version
    assert status.title in capsys.readouterr().out


def test_interactive_launch_delegates_terminal_ownership_to_opentui(
    tmp_path, monkeypatch, capsys
):
    launched: list[Path] = []
    monkeypatch.setattr(
        "core.logs.handler.configure_tui_log_storage", lambda root: None
    )
    monkeypatch.setattr(
        "core.tui.app.launch_opentui_runtime",
        lambda *, project_root: launched.append(project_root) or 0,
    )

    status = launch_tui(project_root=tmp_path)

    assert status.interactive is True
    assert launched == [tmp_path.resolve()]
    assert capsys.readouterr().out == ""


def test_missing_opentui_runtime_returns_actionable_noninteractive_status(
    tmp_path, monkeypatch
):
    monkeypatch.setattr(
        "core.logs.handler.configure_tui_log_storage", lambda root: None
    )

    def fail(**_kwargs):
        raise OpenTUIRuntimeError("Install Bun and retry")

    monkeypatch.setattr("core.tui.app.launch_opentui_runtime", fail)

    status = launch_tui(project_root=tmp_path)

    assert status.interactive is False
    assert status.message == "Install Bun and retry"


def test_tui_main_accepts_dry_run(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)

    assert main(["--dry-run"]).interactive is False


def test_frozen_tui_uses_shared_user_data_root_not_executable_dist(
    tmp_path, monkeypatch
):
    executable = tmp_path / "Programs" / "SuperMedicine" / "dist" / "SuperMedicine.exe"
    executable.parent.mkdir(parents=True)
    monkeypatch.setattr(sys, "frozen", True, raising=False)
    monkeypatch.setattr(sys, "executable", str(executable))
    monkeypatch.delenv("SM_PROJECT_ROOT", raising=False)
    monkeypatch.delenv("SM_CONFIG", raising=False)

    if sys.platform == "win32":
        user_data_root = tmp_path / "LocalAppData"
        monkeypatch.setenv("LOCALAPPDATA", str(user_data_root))
    elif sys.platform == "darwin":
        monkeypatch.setenv("HOME", str(tmp_path))
        user_data_root = tmp_path / "Library" / "Application Support"
    else:
        user_data_root = tmp_path / "xdg-share"
        monkeypatch.setenv("XDG_DATA_HOME", str(user_data_root))

    assert _project_root(None) == (user_data_root / "SuperMedicine").resolve()


@pytest.mark.parametrize(
    ("module_name", "symbol"),
    [
        ("core.tui.screens.chat_view", "ChatView"),
        ("core.tui.screens.workspace_screen", "WorkspaceView"),
        ("core.tui.screens.paper_screen", "PaperView"),
        ("core.tui.screens.permission_screen", "PermissionView"),
        ("core.tui.prompt_input", "PromptInput"),
        ("core.tui.stream_capture", "_capture_current_thread_tui_streams"),
    ],
)
def test_historical_tui_modules_resolve_to_explicit_opentui_aliases(
    module_name, symbol
):
    module = importlib.import_module(module_name)

    assert hasattr(module, symbol)
    assert module.OPENTUI_REPLACEMENT == "core.tui.app.launch_tui"


def test_interactive_tui_reports_nonzero_process_exit(tmp_path, monkeypatch):
    monkeypatch.setattr("core.logs.handler.configure_tui_log_storage", lambda root: None)
    monkeypatch.setattr("core.tui.app.launch_opentui_runtime", lambda **kwargs: 17)
    status = launch_tui(project_root=tmp_path)
    assert not status.interactive
    assert "17" in status.message
