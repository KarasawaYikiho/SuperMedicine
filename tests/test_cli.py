from __future__ import annotations

import pytest

from cli_entry import CLI


def test_cli_paper_delete_requires_id_and_preserves_source(tmp_path, monkeypatch):
    from cli.parser import main

    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path))
    source = tmp_path / "source.txt"
    source.write_text("Example manuscript for indexing.", encoding="utf-8")
    cli = CLI()
    cli.workspace_init("demo")
    paper_id = cli.paper_import("demo", source)["metadata"]["id"]
    args = ["paper", "delete", paper_id, "--workspace", "demo"]
    for extra in ([], ["--confirm", "another"]):
        with pytest.raises(SystemExit) as rejected:
            main(args + extra)
        assert rejected.value.code == 2
        assert cli.paper_show("demo", paper_id)["id"] == paper_id
    main(args + ["--confirm", paper_id])
    assert cli.paper_list("demo") == []
    assert source.exists()


def test_cli_facade_keeps_forwarded_commands_out_of_class_dict(monkeypatch):
    from cli.commands import research

    def fake_workspace_list(cli):
        assert isinstance(cli, CLI)
        return [{"id": "demo"}]

    monkeypatch.setattr(research, "workspace_list", fake_workspace_list)

    assert "workspace_list" not in CLI.__dict__
    assert CLI().workspace_list() == [{"id": "demo"}]


def test_cli_facade_forwards_keyword_arguments(monkeypatch):
    from cli.commands import tools

    def fake_tool_add(cli, workspace_id, selections=None, *, language=None, overwrite=False):
        assert isinstance(cli, CLI)
        return {
            "workspace": workspace_id,
            "selections": selections,
            "language": language,
            "overwrite": overwrite,
        }

    monkeypatch.setattr(tools, "tool_add", fake_tool_add)

    assert "tool_add" not in CLI.__dict__
    assert CLI().tool_add(
        "trial",
        selections=["1"],
        language="python",
        overwrite=True,
    ) == {
        "workspace": "trial",
        "selections": ["1"],
        "language": "python",
        "overwrite": True,
    }


def test_cli_facade_forwards_llm_commands(monkeypatch):
    from cli.commands import execution

    def fake_llm_list(cli):
        assert isinstance(cli, CLI)
        return {"providers": []}

    monkeypatch.setattr(execution, "llm_list", fake_llm_list)

    assert "llm_list" not in CLI.__dict__
    assert CLI().llm_list() == {"providers": []}


def test_cli_facade_exposes_persisted_multi_agent_switch(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    cli = CLI()

    assert cli.multi_agent_status() == {"enabled": False}
    enabled = cli.multi_agent_set(True)

    assert enabled["enabled"] is True
    assert "四角色" in enabled["message"]
    assert CLI().multi_agent_status() == {"enabled": True}


def test_cli_parser_can_enable_and_disable_multi_agent(tmp_path, monkeypatch):
    from cli.parser import main

    monkeypatch.chdir(tmp_path)

    main(["multi-agent", "enable"])
    assert CLI().multi_agent_status()["enabled"] is True
    main(["multi-agent", "disable"])
    assert CLI().multi_agent_status()["enabled"] is False


def test_cli_test_reports_source_suite_unavailable_in_wheel_layout(tmp_path, monkeypatch):
    captured = {}
    method_globals = CLI.test.__globals__
    monkeypatch.setitem(method_globals, "__file__", str(tmp_path / "cli_entry.py"))
    monkeypatch.setitem(
        method_globals, "_log_json", lambda value: captured.update(value)
    )

    result = CLI().test()

    assert result == captured
    assert result["status"] == "unavailable"
    assert result["reason"] == "source_tests_not_installed"
    assert result["self_check_command"] == "supermedicine diagnose"


def test_cli_test_refuses_recursive_pytest_execution(monkeypatch):
    captured = {}
    monkeypatch.setenv("PYTEST_CURRENT_TEST", "outer-suite")
    monkeypatch.setitem(
        CLI.test.__globals__, "_log_json", lambda value: captured.update(value)
    )

    result = CLI().test()

    assert result == captured
    assert result["status"] == "unavailable"
    assert result["reason"] == "source_test_run_already_active"


def test_cli_main_calls_freeze_support_before_argument_dispatch(monkeypatch):
    from cli import facade

    calls = []
    monkeypatch.setattr(
        facade.multiprocessing, "freeze_support", lambda: calls.append("freeze")
    )
    monkeypatch.setattr(
        facade, "_cli_main", lambda arguments: calls.append(("dispatch", arguments))
    )

    facade.main(["status"])

    assert calls == ["freeze", ("dispatch", ["status"])]


def test_bridge_self_test_failure_exits_nonzero(monkeypatch, capsys):
    from cli import facade
    from core.tui import bridge

    monkeypatch.setattr(facade.multiprocessing, "freeze_support", lambda: None)
    monkeypatch.setattr(
        bridge,
        "bridge_worker_self_test",
        lambda: {"ok": False, "request": "failed"},
    )

    with pytest.raises(SystemExit) as raised:
        facade.main(["--bridge-self-test"])

    assert raised.value.code == 1
    assert '"ok": false' in capsys.readouterr().out
