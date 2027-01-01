"""Command contracts from a project outside the source or installed package."""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

from cli.facade import CLI, main
from core import __version__, runtime_paths
from core.runtime_paths import RuntimePaths


def test_cli_outside_checkout_uses_project_state_and_bundled_plugins(tmp_path, monkeypatch):
    cwd = tmp_path / "unrelated"
    project = tmp_path / "chosen project"
    config = tmp_path / "private" / "config.yaml"
    cwd.mkdir()
    monkeypatch.chdir(cwd)
    monkeypatch.setenv("SM_PROJECT_ROOT", str(project))
    monkeypatch.setenv("SM_CONFIG", str(config))

    cli = CLI()
    created = cli.workspace_init("study")
    assert Path(created["path"]) == project / "workspaces" / "study"
    assert cli.paper_list("study") == []
    assert cli.experience_list("study") == []
    assert cli.tool_scan()["python"]
    cli.multi_agent_set(False)
    assert config.is_file()
    assert CLI().multi_agent_status() == {"enabled": False}
    result = cli.run(
        "local lookup",
        workspace="study",
        plugin="rag-interface",
        action="rag.query",
        params={"query": "quasar", "provider": "local"},
    )
    assert result["status"] == "success", result
    assert result["metadata"]["harness"]["finalized"] is True
    assert result["output"]["results"] == []
    assert (config.parent / "data.db").is_file()
    assert not (project / "plugins").exists()
    assert list(cwd.iterdir()) == []


def test_injected_paths_apply_to_all_forwarded_commands(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    paths = RuntimePaths.resolve(
        project_root=tmp_path / "project",
        config_path=tmp_path / "settings" / "configured.yaml",
    )
    cli = CLI(paths=paths)
    cli.workspace_init("fixture")
    assert cli.paper_list("fixture") == []
    assert cli.experience_list("fixture") == []
    cli.multi_agent_set(True)
    assert paths.config_path.is_file()
    assert CLI(paths=paths).multi_agent_status() == {"enabled": True}
    assert not (tmp_path / "workspaces").exists()
    assert not (tmp_path / "runtime-state").exists()


@pytest.mark.parametrize("packaging", ["wheel", "frozen"])
def test_installed_command_root_is_stable_and_keeps_legacy_projects(
    tmp_path, monkeypatch, packaging
):
    package = tmp_path / "package"
    cwd = tmp_path / "cwd"
    state = tmp_path / "outside" / "app.yaml"
    (cwd / "workspaces").mkdir(parents=True)
    package.mkdir()
    monkeypatch.chdir(cwd)
    monkeypatch.delenv("SM_PROJECT_ROOT", raising=False)
    monkeypatch.setenv("SM_CONFIG", str(state))
    monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "xdg"))
    monkeypatch.setattr(sys, "platform", "linux")
    monkeypatch.setattr(runtime_paths, "__file__", str(package / "core" / "runtime_paths.py"))
    monkeypatch.setattr(sys, "frozen", packaging == "frozen", raising=False)
    monkeypatch.setattr(sys, "executable", str(package / "app"))
    if packaging == "wheel":
        (package / f"supermedicine-{__version__}.dist-info").mkdir()

    expected = tmp_path / "xdg" / "SuperMedicine"
    assert CLI().paths.project_root == expected
    state.parent.mkdir()
    state.write_text("{}\n", encoding="utf-8")
    assert CLI().paths.project_root == expected
    assert CLI().paths.config_path == state
    assert CLI().paths.resource_root == package
    assert not (package / ".supermedicine").exists()

    metadata = cwd / "workspaces" / "existing" / "workspace.yaml"
    metadata.parent.mkdir()
    metadata.write_text("id: existing\n", encoding="utf-8")
    assert CLI().paths.project_root == cwd
    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path / "explicit"))
    assert CLI().paths.project_root == tmp_path / "explicit"


def test_init_and_logs_share_selected_root(
    tmp_path, monkeypatch
):
    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path / "project"))
    monkeypatch.delenv("SM_CONFIG", raising=False)
    called = []
    monkeypatch.setattr(CLI, "init", lambda self, project_dir, **kwargs: called.append(project_dir))
    main(["init"])
    main(["init", "--dir", "explicit"])
    assert called == [tmp_path / "project", tmp_path / "explicit"]
    for project in called:
        assert list((project / ".supermedicine" / "logs").glob("*.log"))
    assert not (tmp_path / ".supermedicine").exists()


def test_tui_failure_is_not_a_successful_command(tmp_path, monkeypatch, capsys):
    from core.tui.app import TUIStatus

    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path / "project"))

    def unavailable(*, dry_run, project_root):
        assert project_root == tmp_path / "project"
        return TUIStatus("OpenTUI", "runtime unavailable", {}, False)

    monkeypatch.setattr("core.tui.app.launch_tui", unavailable)
    with pytest.raises(SystemExit) as raised:
        main(["tui"])
    assert raised.value.code == 1
    assert "runtime unavailable" in capsys.readouterr().err
    main(["tui", "--dry-run"])


def test_wheel_test_command_does_not_run_other_packages_tests(tmp_path, monkeypatch):
    tests = tmp_path / "tests"
    tests.mkdir()
    (tests / "test_cli.py").touch()
    monkeypatch.setattr("cli.facade.__file__", str(tmp_path / "cli" / "facade.py"))
    assert CLI().test()["reason"] == "source_tests_not_installed"


def test_diagnostics_match_bundled_plugins_and_injected_config(tmp_path):
    from core.services import PermissionLogSystemService

    project = tmp_path / "project"
    (project / "plugins" / "tools").mkdir(parents=True)
    paths = RuntimePaths.resolve(
        project_root=project, config_path=tmp_path / "private" / "config.yaml"
    )
    cli = CLI(paths=paths)
    cli.multi_agent_set(True)
    runtime = cli.diagnose()["required_runtime"]
    assert runtime["harness"]["healthy"] is True
    assert runtime["rag"]["healthy"] is True
    assert runtime["agents"]["mode"] == "multi"
    assert Path(runtime["rag"]["index"]) == paths.data_root / "rag" / "local"
    status = PermissionLogSystemService(
        project, config_path=paths.config_path
    ).application_status()
    assert status.ok and status.data["required_runtime"] == runtime
    assert status.data["plugin_count"] >= 2

    # Explicitly broken bundles must not silently borrow source plugins.
    broken = RuntimePaths.resolve(project_root=project, source_root=tmp_path / "empty")
    assert CLI(paths=broken).diagnose()["required_runtime"]["harness"]["healthy"] is False
