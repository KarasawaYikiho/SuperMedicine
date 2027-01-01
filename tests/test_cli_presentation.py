"""Terminal summaries, script compatibility, and opt-in diagnostic output."""

from __future__ import annotations

import json
import logging
import sys
from types import SimpleNamespace

import pytest

from cli.parser import main


def test_quick_help_does_not_touch_storage(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path / "unused"))
    monkeypatch.setenv("SM_CONFIG", str(tmp_path / "config.yaml"))
    monkeypatch.setenv("WT_SESSION", "test")
    monkeypatch.setenv("TERM", "xterm")
    monkeypatch.delenv("NO_COLOR", raising=False)
    monkeypatch.setattr(sys.stdout, "isatty", lambda: True)
    main([])
    overview = capsys.readouterr().out
    assert len(overview.splitlines()) == 3
    assert "\x1b[1msupermedicine" in overview and "supermedicine --help" in overview
    monkeypatch.setenv("NO_COLOR", "1")
    main([])
    assert "\x1b" not in capsys.readouterr().out
    monkeypatch.delenv("NO_COLOR")
    monkeypatch.setenv("TERM", "dumb")
    main([])
    assert "\x1b" not in capsys.readouterr().out
    monkeypatch.setenv("TERM", "xterm")
    monkeypatch.setattr(sys.stdout, "isatty", lambda: False)
    main([])
    assert "\x1b" not in capsys.readouterr().out
    for group in ("log", "paper", "multi-agent"):
        main([group])
        assert f"supermedicine {group} --help" in capsys.readouterr().out
    assert list(tmp_path.iterdir()) == []


def test_status_keeps_diagnostics_on_demand(tmp_path, monkeypatch, capsys):
    config = tmp_path / "config.yaml"
    monkeypatch.setenv("SM_CONFIG", str(config))
    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path))
    main(["status"])
    assert "[WARN]CLI_CONFIG_MISSING:" in capsys.readouterr().err
    config.write_text("{}\n", encoding="utf-8")
    main(["status"])
    short = capsys.readouterr().err
    assert len(short.splitlines()) == 1
    assert short.startswith("[INFO]CLI_RUNTIME_STATUS: SuperMedicine ")
    assert "Harness OK" in short and "RAG OK" in short
    main(["status", "-v"])
    details = capsys.readouterr().err
    assert "CLI_CONFIG_READY" in details and "CLI_PLUGINS_DISCOVERED" in details
    assert "CLI_TESTS_DISCOVERED" not in details


def test_console_filter_keeps_background_events_in_launch_log(tmp_path, monkeypatch, capsys):
    from cli.facade import CLI

    monkeypatch.setenv("SM_CONFIG", str(tmp_path / "config.yaml"))
    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path))

    def status(self, *, verbose):
        log = logging.getLogger("core.cli_test")
        log.info("background detail")
        log.warning("important warning")

    monkeypatch.setattr(CLI, "status", status)
    main(["status"])
    console = capsys.readouterr().err
    assert "important warning" in console and "background detail" not in console
    launch, = (tmp_path / "logs").glob("*.log")
    assert "background detail" in launch.read_text(encoding="utf-8")
    main(["status", "--verbose"])
    assert "background detail" in capsys.readouterr().err


@pytest.mark.parametrize("terminal, options", [(False, []), (True, ["--json"]), (True, [])])
def test_chat_shows_only_visible_content_on_terminal(tmp_path, monkeypatch, capsys, terminal, options):
    from core import kernel

    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path))
    monkeypatch.setattr(sys.stderr, "isatty", lambda: terminal)
    result = {
        "status": "success",
        "action": "llm.chat",
        "output": "回答 [2]\x1b[2K",
        "metadata": {
            "sources": [{}, {"title": "论文标题", "page": 3}],
            "citation_review": {"status": "unverified"},
        },
        "llm_response": {"trace": "private-trace"},
    }
    # No plugin discovery method is needed at the CLI layer.
    monkeypatch.setattr(kernel, "Kernel", lambda **kwargs: SimpleNamespace(execute_task=lambda *a, **kw: result))
    main(["run", "private-question", *options])
    output = capsys.readouterr().err
    assert "private-question" not in output and "\x1b" not in output
    if terminal and not options:
        assert "回答 [2]" in output and "[2] 论文标题 · 第 3 页" in output
        assert "引用待核实" in output and "private-trace" not in output
    else:
        assert json.loads(output) == result


def test_log_follow_terminal_shows_new_entries_and_resets_on_change(monkeypatch, capsys):
    from cli.commands.tools import log_follow

    monkeypatch.setattr(sys.stderr, "isatty", lambda: True)
    snapshots = iter([
        ("first", 1, ["one"]),
        ("first", 1, ["one"]),
        ("first", 2, ["one", "one"]),
        ("first", 3, ["one", "two"]),
        ("first", 1, ["truncated"]),
        ("next", 1, ["rotated"]),
    ])

    def snapshot(**kwargs):
        name, count, lines = next(snapshots)
        return {"file": name, "entry_count": count, "lines": lines, "storage": {"current_log_file": name}}

    service = SimpleNamespace(follow_log_snapshot=snapshot, require_data=lambda data: data)
    result = log_follow(SimpleNamespace(service=lambda factory: service), iterations=6, interval=0)
    assert result["iterations"] == 6 and result["file"] == "next"
    assert capsys.readouterr().err.splitlines() == [
        "[INFO]LOG_FOLLOW_STATUS: first", "one", "one", "two", "truncated",
        "[INFO]LOG_FOLLOW_STATUS: next", "rotated",
    ]


def test_run_terminal_empty_search_and_verbose_details(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path))
    monkeypatch.setattr(sys.stderr, "isatty", lambda: True)
    command = [
        "run", "local lookup", "--plugin", "rag-interface", "--action", "rag.query",
        "--params-json", '{"query":"quasar","provider":"local"}',
    ]
    main(command)
    assert capsys.readouterr().err.strip() == "[INFO]CLI_SEARCH_EMPTY: 未检索到匹配的文献。"
    main([*command, "-v"])
    detailed = capsys.readouterr().err
    assert "CLI_KERNEL_READY" in detailed and "CLI_TASK_STATE" in detailed
    assert "local lookup" not in detailed.split("{", 1)[0]
    assert '"finalized": true' in detailed


def test_log_follow_ctrl_c_is_a_clean_exit(monkeypatch, capsys):
    def interrupted(*args, **kwargs):
        raise KeyboardInterrupt

    monkeypatch.setattr("cli.commands.tools.log_follow", interrupted)
    main(["log", "follow"])
    assert not capsys.readouterr().err
