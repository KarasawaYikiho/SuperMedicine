"""Conversation history is scoped, ephemeral, optional and separate from evidence."""

from __future__ import annotations

import asyncio
from contextlib import closing
import json
from threading import Event

import pytest
from fastapi.testclient import TestClient

from core.config_center import ConfigCenter
from core.conversation import ContextScope, ContextState, ContextStore, estimate_tokens
from core.llm_client import LLMClient
from core.llm_manager import LLMConfigManager
from core.paper_import import PaperImporter
from core.runtime_paths import RuntimePaths
from core.web.presentation import public_chat_result
from core.web.server import create_app
from core.workspace import WorkspaceManager

CHAT = "/api/v1/chat"
CONTEXT = CHAT + "/context"


class Model(LLMClient):
    def __init__(self):
        self.prompts = []
        self.summaries = []
        self.answer = "这是回答"
        self.summary = "MEMORY_MARKER"

    def chat(self, messages, **kwargs):
        if kwargs:
            self.summaries.append((messages, kwargs))
            if not self.summary:
                raise OSError("sensitive provider failure")
            return {"content": self.summary}
        self.prompts.append(messages)
        return {"content": self.answer, "usage": {"prompt_tokens": 30, "completion_tokens": 5, "raw": "private"}}

    def complete(self, prompt, **kwargs):
        raise AssertionError


@pytest.fixture
def chat(tmp_path, monkeypatch):
    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    model = Model()
    manager = LLMConfigManager(ConfigCenter(paths.config_path))
    config = {"model": "example", "base_url": "https://example.org:8443/prefix/v1", "api_key": "private"}
    assert manager.add_provider("mock", config, set_current=True)["ok"]
    monkeypatch.setattr(LLMConfigManager, "create_client", lambda self: model)
    app = create_app(paths=paths)
    with TestClient(app) as client:
        yield client, model, app.state.runtime


def ask(client, message="问题", cursor="", *, budget=1024, auto=True, **extra):
    extra.setdefault("allow_remote", True)
    extra.setdefault("expected_revision", client.get("/api/v1/llm/current").json()["revision"])
    return client.post(CHAT, json={
        "message": message, "conversation": {"budget": budget, "cursor": cursor, "auto": auto}, **extra,
    })


def update(client, cursor, action="compact", **extra):
    if extra.get("allow_remote"):
        extra.setdefault("expected_revision", client.get("/api/v1/llm/current").json()["revision"])
    return client.post(CONTEXT, json={
        "action": action, "conversation": {"cursor": cursor, "budget": 1024}, **extra,
    })


def test_token_cost_and_snapshot_lifetime():
    assert estimate_tokens("12345文1234🧪a") == 6
    state = ContextState(ContextScope("model")).append("abc", "你好")
    assert state.used == 11
    state = state.append("2", "2").append("3", "3").append("4", "4").compact(1024)
    assert state.compacted == 2 and len(state.recent) == 2 and state.used <= 768
    assert "你好" in state.summary
    store = ContextStore(capacity=2)
    a = store.save(state, 1024, "")["cursor"]
    b = store.save(state, 1024, a)["cursor"]
    c = store.save(state, 1024, b)["cursor"]
    assert store.export(a) is None
    assert store.export(c) == state
    store.clear(state.lineage)
    assert store.export(b) is None and store.save(state, 1024, c) is None
    assert "context" not in public_chat_result({"status": "success", "output": "ok", "context": {"cursor": "forged"}})


def test_expiry_is_preserved_across_worker_restore(monkeypatch):
    import core.conversation as conversation

    store = ContextStore()
    monkeypatch.setattr(conversation, "monotonic", lambda: 10.0)
    state = ContextState(ContextScope("model")).append("question", "answer")
    cursor = store.save(state, 1024, "")["cursor"]
    snapshot = store.export(cursor)
    monkeypatch.setattr(conversation, "monotonic", lambda: 7210.0)
    assert store.export(cursor) is None
    store.restore(cursor, snapshot)
    assert store.export(cursor) is None


def test_decreased_budget_uses_temporary_view_and_only_one_model_summary(chat):
    client, model, _ = chat
    model.answer = "全" * 4100
    full = ask(client, budget=8192, auto=False).json()["context"]
    model.answer = "短"
    resumed = ask(client, cursor=full["cursor"]).json()["context"]
    assert len(model.summaries) == 1 and resumed["method"] == "model"
    assert "全" * 300 not in model.prompts[-1][-2]["content"]
    assert "全" * 4100 in model.summaries[0][0][-1]["content"]
    model.summary = "摘" * 1024
    summary = client.post(CONTEXT, json={
        "conversation": {"cursor": full["cursor"], "budget": 8192},
        "allow_remote": True, "action": "compact",
        "expected_revision": client.get("/api/v1/llm/current").json()["revision"],
    }).json()["context"]
    assert summary["used"] == 1028 and summary["retained"] == 0
    assert ask(client, cursor=summary["cursor"]).json()["context"]["used"] < 1024
    assert "摘" * 300 not in model.prompts[-1][-2]["content"]


def test_chat_automatically_compacts_then_uses_fresh_question_and_summary(chat, tmp_path):
    client, model, _ = chat
    first = ask(client, "记住名称" + "甲" * 415, allow_remote=True).json()
    assert first["usage"] == {"input_tokens": 30, "output_tokens": 5}
    assert first["context"]["turns"] == first["context"]["retained"] == 1
    assert not model.summaries
    second_question = "再看" + "乙" * 380
    second = ask(client, second_question, first["context"]["cursor"], allow_remote=True).json()
    assert model.prompts[-1][-1] == {"role": "user", "content": second_question}
    assert "记住名称" in model.prompts[-1][-2]["content"]
    ctx = second["context"]
    assert ctx["turns"] == 2 and ctx["retained"] == ctx["compacted"] == 1
    assert ctx["method"] == "model" and ctx["summary"] == model.summary
    prompt, options = model.summaries[0]
    assert options == {"max_tokens": 256}
    assert "记住名称" in str(prompt) and "再看" not in str(prompt) and "config_path" not in str(prompt)
    assert ask(client, "下一步", ctx["cursor"]).json()["status"] == "success"
    history = json.loads(model.prompts[-1][-2]["content"])
    assert history["prior_summary"] == model.summary
    assert history["prior_turns"] == [{"question": second_question, "answer": model.answer}]
    assert all(model.summary.encode() not in p.read_bytes() for p in tmp_path.rglob("*") if p.is_file())


def test_auto_disabled_full_manual_resume_and_clear_all_branches(chat):
    client, model, _ = chat
    model.answer = "超" * 10_000
    result = ask(client, auto=False).json()
    assert result["output"] == model.answer and result["context"]["method"] == "none"
    cursor = result["context"]["cursor"]
    assert ask(client, cursor=cursor, auto=False).json()["error"]["code"] == "context_full"
    assert len(model.prompts) == 1
    compacted = update(client, cursor).json()["context"]
    assert compacted["method"] == "local" and compacted["used"] <= 260 and not model.summaries
    assert update(client, compacted["cursor"]).json()["error"]["code"] == "context_empty"
    model.answer = "已恢复"
    fork = ask(client, cursor=compacted["cursor"]).json()["context"]
    assert fork["turns"] == 2 and fork["retained"] == 1
    assert update(client, cursor, action="clear").json() == {"status": "success"}
    for key in (cursor, compacted["cursor"], fork["cursor"]):
        assert ask(client, cursor=key).json()["error"]["code"] == "context_expired"
    assert len(model.prompts) == 2


def test_summary_fallback_respects_permissions_and_secrets(chat, monkeypatch):
    from permission.policy import PermissionResult

    client, model, runtime = chat
    cursor = ask(client, "访问 api_key=hidden-secret").json()["context"]["cursor"]
    model.summary = ""
    failed = update(client, cursor, allow_remote=True)
    assert failed.json()["context"]["method"] == "local"
    assert "hidden-secret" not in failed.text + str(model.summaries)
    assert "sensitive provider failure" not in failed.text
    monkeypatch.setattr(runtime.get_kernel().permission_engine, "check", lambda *a, **k: PermissionResult.DENIED)
    assert update(client, cursor, allow_remote=True).json()["context"]["method"] == "local"
    assert len(model.summaries) == 1


def test_revision_guard_workspace_instance_and_failed_answers(chat, tmp_path):
    client, model, runtime = chat
    manager = WorkspaceManager(tmp_path)
    instance = manager.initialize_workspace("one").metadata.instance_id
    manager.initialize_workspace("two")
    current = client.get("/api/v1/llm/current").json()
    assert current["base_url"] == "https://example.org:8443/prefix/v1" and current["remote"] is True
    assert "hidden" not in str(current) and "private" not in str(current)
    assert ask(client, allow_remote=False).json()["error"]["code"] == "remote_consent_required"
    assert ask(client, expected_revision=None).json()["error"]["code"] == "model_changed"
    first = ask(client, workspace_id="one", expected_revision=current["revision"]).json()["context"]
    assert ask(client, cursor=first["cursor"], workspace_id="two").json()["error"]["code"] == "context_expired"
    assert ask(client, cursor=first["cursor"]).json()["error"]["code"] == "context_expired"
    assert len(model.prompts) == 1
    model.answer = ""
    failed = ask(client, cursor=first["cursor"], workspace_id="one").json()
    assert failed["status"] == "llm_error" and "context" not in failed
    manager.delete_workspace_atomic(manager.workspace_path("one"))
    assert manager.initialize_workspace("one").metadata.instance_id != instance
    assert ask(client, cursor=first["cursor"], workspace_id="one").json()["error"]["code"] == "context_expired"
    assert LLMConfigManager(runtime.chat_config()).add_provider("mock", {"model": "changed"})["ok"]
    assert ask(client, expected_revision=current["revision"]).json()["error"]["code"] == "model_changed"
    assert len(model.prompts) == 2


@pytest.mark.parametrize("host", ["localhost", "127.0.0.1", "[::1]"])
def test_keyless_local_proxy_is_revision_bound_for_chat_and_summary(chat, host, monkeypatch):
    client, model, runtime = chat
    monkeypatch.setenv("OPENAI_API_KEY", "cloud-key")
    endpoint = "http://" + host + ":8080/relay/openai/v1"
    response = client.post("/api/v1/llm/providers", json={
        "provider": "openai", "base_url": endpoint, "model": "local-model", "set_current": True,
    })
    assert response.status_code == 200, response.text
    current = client.get("/api/v1/llm/current").json()
    assert current["remote"] is False and current["base_url"] == endpoint.replace("localhost", "127.0.0.1")
    assert "cloud-key" not in str(current) + str(runtime.chat_config().get_llm_provider_config())
    grant = {"expected_revision": current["revision"], "allow_remote": False}
    first = ask(client, **grant).json()["context"]
    assert update(client, first["cursor"], **grant).json()["context"]["method"] == "model"
    model.answer = "长" * 930
    assert ask(client, **grant).json()["context"]["method"] == "model"
    assert len(model.summaries) == 2
    assert ask(client, expected_revision="stale", allow_remote=False).json()["error"]["code"] == "model_changed"
    assert len(model.prompts) == 2
    rejected = client.post("/api/v1/llm/providers", json={
        "provider": "remote", "base_url": "https://provider.example/v1", "model": "other", "set_current": True,
    })
    assert rejected.status_code == 422 and rejected.json()["error"]["code"] == "missing_api_key"
    assert client.get("/api/v1/llm/current").json() == current


def test_cli_local_init_does_not_copy_cloud_environment_key(tmp_path, monkeypatch):
    from cli.parser import main

    monkeypatch.setenv("SM_PROJECT_ROOT", str(tmp_path))
    monkeypatch.setenv("SM_LLM_API_KEY", "generic-cloud-secret")
    monkeypatch.setenv("OPENAI_API_KEY", "openai-cloud-secret")
    endpoint = "http://127.0.0.1:11434/v1"
    main(["init", "--dir", str(tmp_path), "--provider", "openai", "--base-url", endpoint, "--model", "local"])
    config = ConfigCenter(tmp_path / ".supermedicine/config.yaml")
    values = config.get_llm_provider_config()
    assert values["base_url"] == endpoint and not values.get("api_key") and not values.get("api_key_env")
    assert not LLMConfigManager(config).validate_provider("openai")


def test_endpoint_change_needs_an_explicit_credential_decision(chat):
    client, _, runtime = chat
    endpoint = "/api/v1/llm/providers"
    saved = client.get(endpoint + "/mock").json()
    assert saved["has_api_key"] is True and saved["remote"] is True
    original = client.get("/api/v1/llm/current").json()
    assert client.post(endpoint, json={"provider": "mock", "base_url": original["base_url"] + "/chat/completions"}).is_success
    assert client.get("/api/v1/llm/current").json() == original
    change = {"provider": "mock", "baseURL": "http://localhost:11434/proxy/v1"}
    rejected = client.post(endpoint, json=change)
    assert rejected.status_code == 409 and rejected.json()["error"]["code"] == "credential_change_required"
    assert client.get("/api/v1/llm/current").json() == original
    assert client.post(endpoint, json={**change, "clear_api_key": True, "api_key": "other"}).status_code == 422
    assert client.post(endpoint, json={**change, "clear_api_key": True}).is_success
    details = client.get(endpoint + "/mock").json()
    assert not details["remote"] and not details["has_api_key"]
    assert details["base_url"] == "http://127.0.0.1:11434/proxy/v1"
    assert not runtime.chat_config().get_llm_provider_config("mock").get("api_key")


def test_proxy_credentials_are_masked_and_replaced_with_the_web_key(chat):
    client, model, runtime = chat
    endpoint = "/api/v1/llm/providers"
    headers = {
        "X-Proxy-Auth": "custom-secret", "Authorization": "Bearer header-secret",
        "Cookie": "session-secret", "X-Trace": "trace",
    }
    assert client.post(endpoint, json={
        "provider": "proxy", "model": "local", "base_url": "http://localhost:11434/v1",
        "headers": headers, "set_current": True,
    }).is_success
    public = client.get(endpoint + "/proxy")
    assert public.json()["has_api_key"] and "secret" not in public.text
    model.answer = "custom-secret header-secret session-secret"
    assert "secret" not in ask(client).text
    assert client.post(endpoint, json={"provider": "proxy", "api_key": "new-key"}).is_success
    saved = runtime.chat_config().get_llm_provider_config("proxy")
    assert saved["headers"] == {"X-Trace": "trace"} and saved["api_key"] == "new-key"
    assert client.post(endpoint, json={"provider": "proxy", "headers": headers, "clear_api_key": True}).status_code == 422
    assert client.post(endpoint, json={"provider": "proxy", "headers": headers}).is_success
    assert client.post(endpoint, json={"provider": "proxy", "clear_api_key": True}).is_success
    assert not client.get(endpoint + "/proxy").json()["has_api_key"]
    assert runtime.chat_config().get_llm_provider_config("proxy")["headers"] == {"X-Trace": "trace"}


def test_web_destination_change_does_not_apply_ambient_provider_key(chat, monkeypatch):
    client, _, _ = chat
    monkeypatch.setenv("OPENAI_API_KEY", "ambient-credential")
    endpoint = "/api/v1/llm/providers"
    new = {"provider": "openai", "model": "demo", "base_url": "https://provider.example/v1", "set_current": True}
    assert client.post(endpoint, json=new).json()["error"]["code"] == "missing_api_key"
    assert client.post(endpoint, json={**new, "base_url": "http://localhost:11434/v1"}).is_success
    assert client.post(endpoint, json=new).json()["error"]["code"] == "missing_api_key"
    assert client.post(endpoint, json={**new, "api_key_env": "OPENAI_API_KEY"}).is_success


def test_switch_while_answering_never_sends_history_to_the_new_target(chat, monkeypatch):
    client, model, runtime = chat
    original = model.chat

    def switch_after_answer(messages, **kwargs):
        response = original(messages, **kwargs)
        assert LLMConfigManager(runtime.chat_config()).add_provider("mock", {"model": "new"})["ok"]
        return response

    monkeypatch.setattr(model, "chat", switch_after_answer)
    model.answer = "触发" * 500
    result = ask(client)
    assert result.status_code == 409 and result.json()["error"]["code"] == "context_expired"
    assert len(model.prompts) == 1 and not model.summaries


def test_reader_summary_excludes_evidence_and_cannot_cross_papers(chat, tmp_path):
    client, model, _ = chat
    manager = WorkspaceManager(tmp_path)
    manager.initialize_workspace("library")
    importer = PaperImporter(manager)
    for name in ("one", "two"):
        path = tmp_path / (name + ".md")
        path.write_text("EVIDENCE_" + name, encoding="utf-8")
        importer.import_file("library", path)
    one, two = (p.id for p in importer.list_papers("library"))
    base = "/api/v1/workspaces/library/papers/"
    body = {
        "message": "讨论这篇文章", "page": 1, "conversation": {}, "allow_remote": True,
        "expected_revision": client.get("/api/v1/llm/current").json()["revision"],
    }
    result = client.post(base + one + "/ask", json=body).json()
    cursor = result["context"]["cursor"]
    body["conversation"]["cursor"] = cursor
    assert client.post(base + one + "/ask", json={**body, "history": []}).status_code == 400
    assert client.post(base + two + "/ask", json=body).json()["error"]["code"] == "context_expired"
    assert ask(client, cursor=cursor, workspace_id="library").json()["error"]["code"] == "context_expired"
    ctx = update(client, cursor, workspace_id="library", paper_id=one, allow_remote=True).json()["context"]
    assert ctx["method"] == "model" and "EVIDENCE_" not in str(model.summaries)
    body["conversation"]["cursor"] = ctx["cursor"]
    assert client.post(base + one + "/ask", json=body).json()["status"] == "success"
    assert model.summary in model.prompts[-1][-3]["content"]
    assert "EVIDENCE_" in model.prompts[-1][-2]["content"]


def test_websocket_progress_and_error_codes(chat):
    client, model, _ = chat
    model.answer = "长" * 900
    grant = {"allow_remote": True, "expected_revision": client.get("/api/v1/llm/current").json()["revision"]}
    with client.websocket_connect("/ws/chat") as ws:
        ws.send_json({"message": "问题", "conversation": {"budget": 1024}, **grant})
        progress = []
        while True:
            frame = ws.receive_json()
            if frame["type"] != "progress":
                break
            progress.append(frame["data"]["message"])
        assert "正在压缩对话上下文…" in progress
        assert frame["data"]["context"]["method"] == "model"
        ws.send_json({"message": "问题", "conversation": {"cursor": "stale"}, **grant})
        assert ws.receive_json()["code"] == "context_expired"


@pytest.mark.parametrize("fields", [
    {"budget": True}, {"budget": 8193}, {"budget": 1023}, {"auto": 1}, {"cursor": []},
    {"summary": "fake"}, {"history": []}, None,
])
def test_invalid_history_is_rejected_before_model_calls(chat, fields):
    client, model, _ = chat
    response = client.post(CHAT, json={"message": "问题", "conversation": fields})
    assert response.status_code == 400 and not model.prompts


@pytest.mark.parametrize(("text", "public"), [
    ("a<THINK>inner\n<analysis>draft</analysis>\n</tHiNk>b", "ab"),
    ("<thinking style='x'>discard</thinking>result", "result"),
    ("result<reasoning>unfinished\nnot public", "result"),
    ("<|channel|>analysis<|message|>draft<|end|><|start|>assistant<|channel|>final<|message|>done", "done"),
    ("<reasoning_content>draft</reasoning_content>P < 0.05 [3]", "P < 0.05 [3]"),
    ("```xml\n<think>sample</think>\n```\n<think>draft</think>done", "```xml\n<think>sample</think>\n```\ndone"),
    ("~~~xml\n<analysis>sample</analysis>\n~~~\nDone.", "~~~xml\n<analysis>sample</analysis>\n~~~\nDone."),
    ("Use `<think>`. <thought>draft</thought>Example.", "Use `<think>`. Example."),
    ("``<think>`demo</think>``", "``<think>`demo</think>``"),
    ("A <think>say `</think>` in code\nsecret</think>B", "A B"),
    ("<analysis_result>T < 1</analysis_result>", "<analysis_result>T < 1</analysis_result>"),
])
def test_visible_text_matches_arbitrary_transport_boundaries(text, public):
    from core.llm_output import VisibleText, visible_text

    assert visible_text(text) == public
    for width in (1, 2, 5, 11, len(text)):
        stream = VisibleText()
        parts = [stream.feed(text[i:i + width]) for i in range(0, len(text), width)]
        assert "".join(parts) + stream.feed("", final=True) == public


@pytest.mark.parametrize("interrupt_summary", [False, True])
@pytest.mark.parametrize("queued", [0, 2, 9])
def test_websocket_close_revokes_pending_answer_and_summary(chat, monkeypatch, interrupt_summary, queued):
    client, model, runtime = chat
    started, release, finished = Event(), Event(), Event()
    saved = []
    original = model.chat
    execute = runtime.execute_chat_message

    def wait_for_stop(messages, **kwargs):
        if bool(kwargs) == interrupt_summary:
            started.set()
            assert release.wait(10)
        return original(messages, **kwargs)

    def record_execution(*args, **kwargs):
        try:
            return execute(*args, **kwargs)
        finally:
            finished.set()

    monkeypatch.setattr(model, "chat", wait_for_stop)
    monkeypatch.setattr(runtime, "execute_chat_message", record_execution)
    monkeypatch.setattr(runtime.context_store, "save", lambda *args: saved.append(args))
    model.answer = "长" * 920
    grant = {"allow_remote": True, "expected_revision": client.get("/api/v1/llm/current").json()["revision"]}
    # Wait for the ASGI route to return before TestClient cancels its task.
    # This distinguishes a real disconnect from the test portal shutting down.
    closed = Event()
    sent = []

    async def observe_close(scope, receive, send):
        async def record(frame):
            sent.append(frame)
            await send(frame)

        await client.app(scope, receive, record)
        closed.set()

    with closing(TestClient(observe_close)) as observer, observer.websocket_connect("/ws/chat") as ws:
        try:
            ws.send_json({"message": "已停止", "conversation": {"budget": 1024}, **grant})
            assert started.wait(5)
            for _ in range(queued):
                ws.send_json({"message": "待处理", "conversation": {}, **grant})
            if queued != 9:
                ws.close()
            assert closed.wait(5)
        finally:
            release.set()
        assert finished.wait(5)
    assert sent[0]["type"] == "websocket.accept"
    if queued == 9:
        assert sent[-1]["type"] == "websocket.close" and sent[-1]["code"] == 1013
    assert all(json.loads(f["text"])["type"] == "progress" for f in sent if f["type"] == "websocket.send")
    assert len(model.prompts) == 1
    assert not saved
    assert len(model.summaries) == int(interrupt_summary)


def test_http_disconnect_prevents_a_manual_summary_commit(chat, monkeypatch):
    from fastapi import Request

    from core.web.errors import APIError
    from core.web.routes import _until_disconnect

    client, model, runtime = chat
    cursor = ask(client).json()["context"]["cursor"]
    revision = client.get("/api/v1/llm/current").json()["revision"]
    started, release = Event(), Event()
    original = model.chat
    saved = []

    def blocking_summary(messages, **kwargs):
        started.set()
        assert release.wait(5)
        return original(messages, **kwargs)

    monkeypatch.setattr(model, "chat", blocking_summary)
    monkeypatch.setattr(runtime.context_store, "save", lambda *args: saved.append(args))

    async def disconnect():
        assert await asyncio.to_thread(started.wait, 5)
        asyncio.get_running_loop().call_soon(release.set)
        return {"type": "http.disconnect"}

    async def invoke():
        with pytest.raises(APIError) as error:
            await _until_disconnect(
                Request({"type": "http"}, receive=disconnect), runtime.update_context,
                workspace_id=None, conversation={"cursor": cursor}, action="compact",
                allow_remote=True, expected_revision=revision,
            )
        assert error.value.code == "cancelled"

    asyncio.run(invoke())
    assert not saved and runtime.context_store.export(cursor) is not None


def test_websocket_preserves_pipelined_questions(chat):
    client, model, _ = chat
    grant = {"allow_remote": True, "expected_revision": client.get("/api/v1/llm/current").json()["revision"]}
    with client.websocket_connect("/ws/chat") as ws:
        for question in ("第一问", "第二问"):
            ws.send_json({"message": question, "conversation": {}, **grant})
        for _ in range(2):
            while (frame := ws.receive_json())["type"] == "progress":
                pass
            assert frame["type"] == "result" and frame["data"]["status"] == "success"
    assert [prompt[-1]["content"] for prompt in model.prompts] == ["第一问", "第二问"]


def test_progress_only_projects_known_stages_and_complete_safe_lines():
    from core.web.presentation import ChatProgress

    stream = ChatProgress()
    bad = {"message": "secret", "content": "secret", "agent": "secret", "payload": "secret"}
    for kind in ("reasoning", "thinking_content", "thinking_done", "tool", "status"):
        assert stream.take({"kind": kind, **bad}) is None
    assert stream.take({"kind": "status", "stage": ["fake"], **bad}) is None
    stage = {"kind": "status", "stage": "generating", **bad}
    assert stream.take(stage) == {
        "kind": "status", "stage": "generating", "message": "正在生成回答…", "agent": "",
    }
    assert stream.take(stage) is None
    parts = ["<thi", "nk>hidden\n", "hidden\n</think>api_", "key=hidden\nsafe\nunfinished"]
    events = [stream.take({"kind": "assistant_delta", "content": part}) for part in parts]
    assert events[-1]["message"].endswith("safe\n")
    assert "hidden" not in str(events) and "unfinished" not in str(events)


def test_websocket_phases_and_hidden_chunks_are_not_saved_or_replayed(chat, monkeypatch):
    client, model, runtime = chat
    model.summary = "<think>summary-draft</think>摘要"

    def stream(messages):
        yield {"reasoning_content": "provider-draft"}
        yield {"type": "thinking", "text": "structured-draft"}
        yield {"delta": "<thi"}
        yield {"delta": "nk>body-draft\nstill-hidden</think>可见 [1] pri"}
        yield {"delta": "vate\n" + "长" * 860}

    monkeypatch.setattr(model, "chat_stream", stream)
    grant = {"allow_remote": True, "expected_revision": client.get("/api/v1/llm/current").json()["revision"]}
    with client.websocket_connect("/ws/chat") as ws:
        ws.send_json({"message": "总结", "conversation": {"budget": 1024}, **grant})
        frames = []
        while True:
            frame = ws.receive_json()
            if frame["type"] != "progress":
                break
            frames.append(frame["data"])
    assert frame["type"] == "result" and frame["data"]["status"] == "success"
    assert [f["stage"] for f in frames if f["kind"] == "status"] == [
        "retrieving", "generating", "reviewing", "compacting",
    ]
    assert any("可见 [1] [REDACTED]" in f["message"] for f in frames)
    ctx = frame["data"]["context"]
    assert ctx["summary"] == "摘要" and ctx["method"] == "model"
    saved = runtime.context_store.export(ctx["cursor"])
    shown = str((frames, frame, model.summaries, saved.payload()))
    assert not any(marker in shown for marker in ("draft", "still-hidden", "private", "<think>"))


def test_hidden_only_generation_and_summary_fail_closed(chat):
    client, model, _ = chat
    model.answer = "<think>draft"
    result = ask(client).json()
    assert result["status"] == "llm_error" and "context" not in result
    model.answer = "public"
    cursor = ask(client).json()["context"]["cursor"]
    model.summary = "<analysis>summary draft</analysis>"
    context = update(client, cursor, allow_remote=True).json()["context"]
    assert context["method"] == "local" and "public" in context["summary"]
    assert "draft" not in str(context)


def test_clearing_a_cursor_stops_pending_stream_and_summary(chat, monkeypatch):
    client, model, runtime = chat
    cursor = ask(client).json()["context"]["cursor"]
    grant = {"allow_remote": True, "expected_revision": client.get("/api/v1/llm/current").json()["revision"]}

    def stream(messages):
        runtime.context_store.clear()
        yield {"delta": "stale-answer\n" + "旧" * 900}

    monkeypatch.setattr(model, "chat_stream", stream)
    with client.websocket_connect("/ws/chat") as ws:
        ws.send_json({"message": "继续", "conversation": {"cursor": cursor, "budget": 1024}, **grant})
        while True:
            frame = ws.receive_json()
            assert "stale-answer" not in str(frame)
            if frame["type"] != "progress":
                break
    assert frame["code"] == "context_expired" and not model.summaries


def test_provider_blocks_and_tool_results_stay_separate():
    from core.llm_providers.base import ConfiguredLLMClient
    from core.llm_providers.config import LLMProviderConfig

    blocks = [{"type": "thinking", "text": "draft"}, {"type": "output_text", "text": "body"}]
    model = ConfiguredLLMClient(LLMProviderConfig.from_mapping("sample", {"model": "sample"}))
    assert model._parse_openai_responses_response({"output": [
        {"type": "reasoning", "content": "draft"},
        {"type": "message", "role": "user", "content": "input"},
        {"type": "message", "role": "assistant", "content": blocks},
    ]})["content"] == "body"
    assert model._parse_openai_chat_response({"choices": [{"message": {"content": blocks}}]})["content"] == "body"
    message = "<analysis>record</analysis>"
    tool = {"status": "success", "action": "tool.run", "plugin": "tool", "output": {"message": message}}
    assert public_chat_result(tool)["output"] == message


@pytest.fixture
def reader_stream(chat, tmp_path):
    client, model, runtime = chat
    manager = WorkspaceManager(tmp_path)
    manager.initialize_workspace("reader")
    source = tmp_path / "stream.md"
    source.write_text("Selected sentence.\nUnselected appendix.", encoding="utf-8")
    paper = PaperImporter(manager).import_file("reader", source).metadata.id
    body = {
        "message": "总结", "page": 1, "selection": "Selected sentence.",
        "conversation": {"budget": 1024}, "allow_remote": True,
        "expected_revision": client.get("/api/v1/llm/current").json()["revision"],
    }
    return client, model, runtime, paper, body


def _read_frames(client, paper, body):
    result = client.post(
        f"/api/v1/workspaces/reader/papers/{paper}/ask", json=body,
        headers={"Accept": "application/x-ndjson"},
    )
    assert result.status_code == 200 and result.headers["content-type"] == "application/x-ndjson"
    assert result.headers["cache-control"] == "no-store"
    assert result.content.endswith(b"\n")
    return [json.loads(line) for line in result.content.splitlines()]


def test_reader_ndjson_reviewed_unicode_frames_and_legacy_negotiation(reader_stream):
    client, model, _, paper, body = reader_stream
    expected = "摘录🙂" * 310 + "\n第二行 [1]"
    model.answer = "<think>hidden-draft\n</think>" + expected
    frames = _read_frames(client, paper, body)
    assert frames[:4] == [
        {"type": "phase", "phase": name} for name in ("retrieving", "generating", "reviewing", "compacting")
    ]
    chunks = frames[4:-1]
    assert len(chunks) > 1 and all(
        set(f) == {"type", "text"} and f["type"] == "delta" and 0 < len(f["text"].encode()) <= 256
        for f in chunks
    )
    assert "".join(f["text"] for f in chunks) == expected
    assert frames[-1]["type"] == "done"
    result = frames[-1]["result"]
    assert result["status"] == "success" and result["context"]["method"] == "model"
    assert result["usage"] == {"input_tokens": 30, "output_tokens": 5}
    assert result["metadata"]["sources"][0]["paper_id"] == paper
    assert result["metadata"]["sources"][0]["snippet"] == body["selection"]
    assert not result.keys() & {"text", "output", "display", "llm_response"}
    assert "hidden-draft" not in str(frames) and "Unselected appendix" not in str(frames)
    model.answer = "继续 [1]"
    body["conversation"]["cursor"] = result["context"]["cursor"]
    assert _read_frames(client, paper, body)[-1]["result"]["context"]["turns"] == 2
    assert model.summary in str(model.prompts[-1])
    url = f"/api/v1/workspaces/reader/papers/{paper}/ask"
    for data, accept in ((body, "application/json"), (body, "application/x-ndjson;q=0"),
                         ({"message": "总结", "page": 1}, "application/x-ndjson")):
        legacy = client.post(url, json=data, headers={"Accept": accept})
        assert legacy.headers["content-type"] == "application/json"
        assert legacy.json()["output"] == model.answer


def test_reader_stream_has_one_safe_terminal_error_and_no_drafts(reader_stream, monkeypatch):
    client, model, _, paper, body = reader_stream
    for invalid, code in (
        ({"selection": "other page"}, "invalid_selection"),
        ({"allow_remote": False}, "remote_consent_required"),
        ({"conversation": {"cursor": "expired"}}, "context_expired"),
        ({"history": []}, "invalid_context"),
    ):
        events = _read_frames(client, paper, {**body, **invalid})
        assert events[-1]["type"] == "error" and events[-1]["error"]["code"] == code
        assert all(f["type"] == "phase" for f in events[:-1])
    assert not model.prompts

    def stream(messages):
        yield {"delta": "do-not-publish\n"}
        yield {"error": {"code": "incomplete_response", "message": "provider-internal"}}

    monkeypatch.setattr(model, "chat_stream", stream)
    events = _read_frames(client, paper, body)
    assert [event["type"] for event in events] == ["phase", "phase", "error"]
    assert events[-1]["error"]["code"] == "incomplete_response"
    assert not any(key in str(events) for key in ("do-not-publish", "provider-internal", "cursor", "sources"))


def test_reader_stream_phases_are_live_and_disconnect_blocks_summary_commit(reader_stream, monkeypatch):
    from core.paper_import.reader import PaperQuestion
    from core.web.reader_stream import reader_events

    _, model, runtime, paper, body = reader_stream
    page = runtime.service("paper_rag").read_page("reader", paper, 1).data
    question = PaperQuestion.parse({"message": body["message"], "page": 1})
    started, release, finished = Event(), Event(), Event()
    saved = []
    original = model.chat
    model.answer = "长" * 900 + " [1]"

    def wait_for_summary(messages, **kwargs):
        if kwargs:
            started.set()
            assert release.wait(10)
        return original(messages, **kwargs)

    def work(report, cancelled):
        try:
            return runtime.execute_reader(
                page, question, conversation=body["conversation"], allow_remote=True,
                expected_revision=body["expected_revision"], progress_callback=report, cancelled=cancelled,
            )
        finally:
            finished.set()

    monkeypatch.setattr(model, "chat", wait_for_summary)
    monkeypatch.setattr(runtime.context_store, "save", lambda *args: saved.append(args))

    async def consume():
        events = reader_events(work)
        try:
            for phase in ("retrieving", "generating", "reviewing", "compacting"):
                frame = await asyncio.wait_for(anext(events), 5)
                assert json.loads(frame) == {"type": "phase", "phase": phase}
            assert await asyncio.to_thread(started.wait, 5)
            assert not finished.is_set()
        finally:
            await events.aclose()
            release.set()
        assert await asyncio.to_thread(finished.wait, 5)

    asyncio.run(consume())
    assert not saved
