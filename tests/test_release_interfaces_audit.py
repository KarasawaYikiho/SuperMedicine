"""User-facing errors and workspace boundaries across the product interfaces."""

import ctypes
import shutil
import subprocess
import sys
from pathlib import Path
from threading import Event
from types import SimpleNamespace

import pytest

from core.runtime_paths import RuntimePaths
from core.tui.service_bridge import bridge_request


def test_streaming_bridge_redacts_split_fields_and_keeps_final_citations(tmp_path, monkeypatch):
    from core.application import ApplicationFacade
    from core.tui.bridge import BridgeContext, _call_facade
    from core.web.runtime import WebRuntime

    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    app = ApplicationFacade(paths)
    frames = []
    context = BridgeContext(lambda kind, value: frames.append((kind, value)), Event())

    def chat(self, message, *, progress_callback, **kwargs):
        progress_callback({"kind": "assistant_delta", "content": "api_"})
        progress_callback({"kind": "thinking_content", "message": "private"})
        assert frames == []
        progress_callback({"kind": "assistant_delta", "content": "key=private\nVisible line\npartial"})
        return {
            "status": "success", "output": "Final answer",
            "metadata": {"sources": [{"title": "Source", "page": 4}]},
        }

    monkeypatch.setattr(WebRuntime, "execute_chat_message", chat)
    result = _call_facade(app, "ui.request", {
        "operation": "submit", "route": "chat", "workspace_id": "", "stream": True, "value": "ask",
    }, context)
    assert len(frames) == 1 and frames[0][0] == "chunk"
    assert "Visible line" in frames[0][1] and "private" not in str(frames) and "partial" not in str(frames)
    assert "Final answer" in result["data"]["message"]
    assert "Source · 第 4 页" in result["data"]["message"]


def test_tui_saved_view_survives_a_new_catalog(tmp_path):
    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    assert bridge_request({
        "operation": "state", "action": "set", "key": "current_view", "value": "paper",
    }, paths)["ok"]
    catalog = bridge_request({"operation": "catalog"}, paths)
    assert catalog["data"]["runtime_state"]["current_view"] == "paper"


def test_tui_rejects_another_clients_workspace_before_dispatch(tmp_path, monkeypatch):
    from core.web.runtime import WebRuntime

    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    create = {"operation": "submit", "route": "workspace"}
    assert bridge_request({**create, "value": "first"}, paths)["ok"]
    assert bridge_request({**create, "value": "second"}, paths)["ok"]
    calls = []
    monkeypatch.setattr(
        WebRuntime, "execute_chat_message",
        lambda *a, **kw: calls.append(kw["workspace_id"]) or {"status": "success", "output": "answer"},
    )
    for route, value in [
        ("chat", "question"), ("experience", "note"), ("paper", "paper.txt"),
        ("tool", "init"), ("dialog", ""),
    ]:
        request = {
            "operation": "submit" if route == "chat" else "action",
            "route": route, "value": value,
        }
        for stale in ("first", ""):
            result = bridge_request({**request, "workspace_id": stale}, paths)
            assert result["error"]["code"] == "workspace_changed"
    assert calls == []
    assert bridge_request({
        "operation": "submit", "route": "chat", "workspace_id": "second", "value": "question",
    }, paths)["ok"]
    assert calls == ["second"]


@pytest.mark.parametrize("frame", [None, [], {"type": "auth", "token": 123}, b"binary"])
def test_websocket_returns_a_controlled_error_for_invalid_auth_frames(tmp_path, frame):
    from fastapi.testclient import TestClient

    from core.web.server import create_app

    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    with (
        TestClient(create_app(auth_token="a" * 32, paths=paths)) as client,
        client.websocket_connect("/ws/chat") as websocket,
    ):
        if isinstance(frame, bytes):
            websocket.send_bytes(frame)
        else:
            websocket.send_json(frame)
        assert websocket.receive_json()["code"] == "authentication_required"
        assert websocket.receive()["code"] == 1008


def test_websocket_rejects_invalid_encoding_and_recovers_from_invalid_chat_frames(tmp_path):
    from fastapi.testclient import TestClient

    from core.web.server import create_app

    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    token = "a" * 32
    with TestClient(create_app(auth_token=token, paths=paths)) as client:
        with client.websocket_connect("/ws/chat") as websocket:
            websocket.close()
        with client.websocket_connect("/ws/chat") as websocket:
            websocket.send_text(r'{"type":"auth","token":"\ud800"}')
            assert websocket.receive_json()["code"] == "invalid_authentication"
            assert websocket.receive()["code"] == 1008
        with client.websocket_connect("/ws/chat") as websocket:
            websocket.send_json({"type": "auth", "token": token})
            assert websocket.receive_json()["type"] == "auth_ok"
            websocket.send_bytes(b"binary")
            assert websocket.receive_json()["type"] == "error"
            websocket.send_text("[" * 2000 + "]" * 2000)
            assert websocket.receive_json()["type"] == "error"
            websocket.send_json({"message": ""})
            assert websocket.receive_json()["content"] == "No message provided"


def test_web_general_notes_require_opt_in_and_can_be_listed(tmp_path, monkeypatch):
    from fastapi.testclient import TestClient

    from core.experience import ExperienceStore
    from core.web.server import create_app

    monkeypatch.setattr(ExperienceStore, "general_confirmed_path", tmp_path / "shared.jsonl")
    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    with TestClient(create_app(paths=paths)) as client:
        assert client.post("/api/v1/workspaces", json={"id": "study"}).is_success
        url = "/api/v1/workspaces/study/experiences"
        note = {"title": "Quality", "summary": "Review citations", "scope": "general"}
        assert client.post(url, json=note).json()["error"]["code"] == "confirmation_required"
        assert client.get(url, params={"include_general": True}).json() == []
        saved = client.post(url, json={**note, "confirm": True}).json()
        assert client.get(url).json() == []
        assert client.get(url, params={"include_general": True}).json() == [saved]


def test_missing_run_workspace_reports_actionable_error(tmp_path, monkeypatch, capsys):
    from cli.parser import main

    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path))
    monkeypatch.setenv("SM_CONFIG", str(tmp_path / "config.yaml"))
    with pytest.raises(SystemExit) as rejected:
        main(["run", "question", "--workspace", "missing"])
    assert rejected.value.code == 2
    error = capsys.readouterr().err
    assert "workspace list" in error and "Traceback" not in error


def test_windowed_gui_reports_startup_failure_without_raw_error(monkeypatch):
    from desktop.__main__ import main

    messages = []
    user32 = SimpleNamespace(MessageBoxW=lambda parent, message, title, kind: messages.append(message))
    monkeypatch.setattr(ctypes, "windll", SimpleNamespace(user32=user32), raising=False)

    def fail_startup():
        raise RuntimeError("private details")

    monkeypatch.setattr("core.web.desktop.launch_desktop", fail_startup)
    monkeypatch.setattr(sys, "platform", "win32")
    monkeypatch.setattr(sys, "stderr", None)
    assert main([]) == 1
    assert len(messages) == 1 and "WebView2" in messages[0]
    assert "private" not in messages[0]


def test_web_frontend_workspace_switch_and_recovery():
    node = shutil.which("node") or shutil.which("bun")
    if not node:
        pytest.skip("The browser adapter test requires Node or Bun")
    subprocess.run(
        [node, str(Path(__file__).with_name("test_web_workspace_views.mjs"))],
        check=True, timeout=15,
    )
