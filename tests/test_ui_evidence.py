"""Regression tests for the shared evidence contract and the native OpenTUI UI."""

from __future__ import annotations

from pathlib import Path
import shutil

import pytest

from core.paper_import.online import OnlinePaper, OnlinePaperClient
from core.runtime_paths import RuntimePaths
from core.tui.opentui_runtime import interaction_matrix_opentui_runtime
from core.tui.service_bridge import bridge_request
from core.web.runtime import WebRuntime


@pytest.mark.parametrize(
    "result,code",
    [
        ({"status": "denied", "output": "ignore me"}, "permission_denied"),
        ({"status": "failed", "error": {"message": "private"}}, "chat_failed"),
        ({"status": "llm_configuration_error"}, "llm_configuration_error"),
        ({"status": "success", "output": None}, "empty_response"),
        ({"status": "success", "output": {}}, "empty_response"),
        ({"output": "not confirmed"}, "chat_failed"),
    ],
)
def test_tui_failures_are_not_success_or_raw_errors(tmp_path, monkeypatch, result, code):
    monkeypatch.setattr(WebRuntime, "execute_chat_message", lambda *a, **kw: result)
    response = bridge_request({"operation": "submit", "route": "chat", "value": "问"}, tmp_path)
    assert response["ok"] is False and response["data"] is None
    assert response["error"]["code"] == code
    assert "private" not in str(response)


def test_http_websocket_and_tui_share_safe_complete_answer(tmp_path, monkeypatch):
    pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient
    from core.web.server import create_app

    result = {
        "status": "success",
        "output": {"message": "段" * 202 + "\n第二段\n\x1b[31mapi_key=private\n末行"},
        "metadata": {
            "sources": [{"id": "A", "page": 3, "title": "标题", "source_path": "/private/path"}],
            "citation_review": {"status": "unknown_reference"},
        },
        "llm_response": {"internal": "private"},
    }
    monkeypatch.setattr(WebRuntime, "execute_chat_message", lambda *a, **kw: result)
    paths = RuntimePaths.resolve(project_root=tmp_path)
    with TestClient(create_app(paths=paths)) as client:
        http = client.post("/api/v1/chat", json={"message": "问"}).json()
        with client.websocket_connect("/ws/chat") as ws:
            ws.send_json({"message": "问"})
            assert ws.receive_json() == {"type": "result", "data": http}
        result.update(status="denied")
        denied = client.post("/api/v1/chat", json={"message": "问"}).json()
        assert denied["output"] is None and denied["error"]["code"] == "permission_denied"
        result.update(status="success")
    tui = bridge_request({"operation": "submit", "route": "chat", "value": "问"}, paths)
    assert tui["data"]["message"] == http["display"]
    assert "段" * 202 + "\n第二段" in http["display"]
    assert "末行" in http["display"] and "标题 · 第 3 页" in http["display"]
    assert "未在检索来源中找到" in http["display"]
    assert http["metadata"]["sources"][0]["page"] == 3
    assert "private" not in str(http) and "\x1b" not in http["display"]


def test_online_candidate_import_is_scoped_and_indexed(tmp_path, monkeypatch):
    paper = OnlinePaper("crossref", "10.0000/test", "Controlled study", abstract="quasar")
    calls = []

    def search(self, query, *, source, limit):
        assert query == "quasar" and source == "crossref" and limit == 10
        return [paper]

    def get(self, source, external_id):
        calls.append((source, external_id))
        return paper

    monkeypatch.setattr(OnlinePaperClient, "search", search)
    monkeypatch.setattr(OnlinePaperClient, "get", get)
    assert bridge_request({"operation": "submit", "route": "workspace", "value": "first"}, tmp_path)["ok"]
    response = bridge_request(
        {"operation": "action", "route": "paper", "value": "search:crossref:quasar"}, tmp_path
    )
    assert response["data"][0]["title"] == "Controlled study" and calls == []
    activate = {
        "operation": "activate", "route": "paper",
        "record": {
            "source": paper.source, "external_id": paper.external_id,
            "workspace_id": response["meta"]["workspace_id"],
        },
    }
    assert bridge_request(activate, tmp_path)["data"]["index_status"] == "imported"
    assert bridge_request({"operation": "submit", "route": "workspace", "value": "second"}, tmp_path)["ok"]
    assert bridge_request(activate, tmp_path)["error"]["code"] == "workspace_changed"
    assert calls == [("crossref", "10.0000/test")]


def test_tool_scan_and_import_preserve_bundle_and_workspace_identity(tmp_path):
    bundle = tmp_path / "bundle"
    for name, entry in (("first", "main.py"), ("r_second", "runner.R")):
        source = bundle / "plugins" / "tools" / name
        source.mkdir(parents=True)
        (source / entry).write_text("# fixture", encoding="utf-8")
    paths = RuntimePaths.resolve(
        project_root=tmp_path / "user", source_root=bundle,
        config_path=tmp_path / "external" / "config.yaml",
    )
    create = {"operation": "submit", "route": "workspace", "value": "one"}
    assert bridge_request(create, paths)["ok"]
    assert paths.config_path.is_file()
    assert not (paths.project_root / ".supermedicine/config.yaml").exists()
    assert bridge_request({"operation": "state"}, paths)["data"]["last_workspace_id"] == "one"
    assert bridge_request({"operation": "submit", "route": "log", "value": "test"}, paths)["ok"]
    assert list((paths.data_root / "logs").glob("*.log"))
    response = bridge_request({"operation": "action", "route": "tool", "value": "r"}, paths)
    assert response["ok"] and len(response["data"]) == 1
    tool = response["data"][0]
    assert tool["language"] == "r" and "source_path" not in tool
    activate = {
        "operation": "activate", "route": "tool",
        "record": {"workspace_id": response["meta"]["workspace_id"], **tool},
    }
    imported = bridge_request(activate, paths)["data"]["imported"]
    assert [item["tool"]["language"] for item in imported] == ["r"]
    pages = bridge_request({"operation": "catalog"}, paths)["data"]["pages"]
    assert "r_second" in pages["tool"][0]["label"]
    assert bridge_request({**create, "value": "two"}, paths)["ok"]
    assert bridge_request(activate, paths)["error"]["code"] == "workspace_changed"
    assert not bridge_request({"operation": "catalog"}, paths)["data"]["pages"]["tool"]


def test_tui_can_configure_provider_by_reference_and_toggle_agents(tmp_path, monkeypatch):
    monkeypatch.setenv("FIXTURE_API_KEY", "not-for-display")
    paths = RuntimePaths.resolve(project_root=tmp_path, config_path=tmp_path / "state/config.yaml")
    add = {
        "operation": "action", "route": "llm",
        "value": "add:demo https://example.invalid/v1 sample FIXTURE_API_KEY max_tokens=260 temperature=0",
    }
    assert bridge_request(add, paths)["ok"]
    assert bridge_request(add, paths)["error"]["code"] == "provider_exists"
    catalog = bridge_request({"operation": "catalog"}, paths)["data"]
    assert catalog["current_provider"] == "demo"
    from core.config_center import ConfigCenter

    saved = ConfigCenter(paths.config_path).get_llm_provider_config("demo")
    assert saved["max_tokens"] == 260 and saved["temperature"] == 0
    assert "not-for-display" not in str(catalog)
    for mode in ("on", "off"):
        result = bridge_request(
            {"operation": "action", "route": "permission", "value": f"multi:{mode}"}, paths
        )
        assert result["data"]["enabled"] is (mode == "on")
        assert bridge_request({"operation": "multi-agent"}, paths)["data"] == result["data"]
    assert paths.config_path.exists() and not (tmp_path / ".supermedicine/config.yaml").exists()


def test_interaction_matrix_executes_bun_and_python_bridge(tmp_path, monkeypatch):
    root = Path(__file__).resolve().parents[1]
    if not shutil.which("bun") or not (root / "node_modules" / "@opentui" / "core").is_dir():
        pytest.skip("Bun and native OpenTUI dependencies are needed for the renderer matrix")
    monkeypatch.delenv("SUPERMEDICINE_OPENTUI_JS_RUNTIME", raising=False)
    completed = interaction_matrix_opentui_runtime(project_root=tmp_path)
    assert completed.returncode == 0, completed.stderr
    assert "SUPERMEDICINE_OPENTUI_MATRIX_OK" in completed.stdout
    assert "mouse=true cancel=true recovered=true actions=14 transport=python" in completed.stdout


def test_display_never_invents_sources_or_renumbers_partial_evidence():
    from core.web.presentation import public_chat_result

    result = {
        "status": "success",
        "output": {"message": "Basic Medicine [2]", "sources": [{"id": "invented"}]},
        "metadata": {"sources": [], "rag": {"status": "empty"}},
    }
    empty = public_chat_result(result)
    assert empty["metadata"]["sources"] == []
    assert "invented" not in empty["display"]
    result["metadata"] = {
        "sources": [{"source_path": "private"}, {"metadata": {"doi": "10.1000/real"}}],
        "rag": {"status": "used"},
    }
    answer = public_chat_result(result)
    assert "Basic Medicine [2]" in answer["display"]
    assert "[2] DOI: 10.1000/real" in answer["display"]
    assert "[1]" not in answer["display"] and "private" not in str(answer)
