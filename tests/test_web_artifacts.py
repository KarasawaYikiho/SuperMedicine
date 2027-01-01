"""Tests for Self Evolution API endpoints."""

from pathlib import Path

import pytest

TestClient = pytest.importorskip("fastapi.testclient").TestClient


@pytest.fixture
def client(tmp_path):
    """Create test client."""
    from core.runtime_paths import RuntimePaths
    from core.web.server import create_app

    app = create_app(
        paths=RuntimePaths.resolve(
            project_root=tmp_path,
            config_path=tmp_path / ".supermedicine" / "config.yaml",
        )
    )
    return TestClient(app)


@pytest.mark.parametrize(
    "url, body",
    [
        ("/permissions/mode", {"mode": "full", "confirm_full": "false"}),
        ("/workspaces/demo/papers/doc/enrich", {"confirm_enrich": 1}),
        ("/workspaces/demo/tools", {"overwrite": "false"}),
        ("/workspaces/demo/tools/python/umap/prepare", {"dry_run": "false"}),
        ("/llm/providers", {"provider": "demo", "set_current": None}),
    ],
)
def test_web_flags_require_literal_booleans(client, url, body):
    response = client.post("/api/v1" + url, json=body)
    assert response.status_code == 400
    assert response.json()["error"]["code"] == "invalid_boolean"


def test_tool_prepare_validates_parameters_without_executing_scripts(client, tmp_path):
    url = "/api/v1/workspaces/demo/tools"
    assert client.post("/api/v1/workspaces", json={"id": "demo"}).status_code == 200
    added = client.post(url, json={"selections": ["python/umap"]})
    assert added.json()["status"] == "imported"
    prepare = url + "/python/umap/prepare"
    params = {"dry_run": True, "output_path": "map.json", "parameters": {"seed": 123}}
    preview = client.post(prepare, json=params)
    assert preview.status_code == 200
    assert preview.json()["command"][-2:] == ["--seed", "123"]
    assert not (tmp_path / "workspaces/demo/map.json").exists()
    for invalid in ({"seed": False}, {"n_neighbors": 1}, {"tool_kind": "other"}, []):
        rejected = client.post(prepare, json={**params, "parameters": invalid})
        assert rejected.status_code == 422 and rejected.json()["error"]["code"] == "tool_error"
    for filename, options in (
        ("map.png", {"n_components": 1}), ("map.csv", {}),
        ("map.json", {"n_neighbors": 20}), ("map.json", {"n_components": 19}),
    ):
        invalid_plan = {**params, "output_path": filename, "parameters": options}
        rejected = client.post(prepare, json=invalid_plan)
        assert rejected.status_code == 422 and rejected.json()["error"]["code"] == "tool_error"
    custom = {**params, "input_path": "larger.csv", "parameters": {"n_components": 1, "n_neighbors": 20}}
    assert client.post(prepare, json=custom).status_code == 200


def test_web_and_terminal_use_the_same_audited_cluster_preview(client, tmp_path, monkeypatch):
    import json

    from core.tui import service_bridge

    base = "/api/v1/workspaces/demo/tools"
    assert client.post("/api/v1/workspaces", json={"id": "demo"}).status_code == 200
    tool = "python/python-data-analysis"
    assert client.post(base, json={"selections": [tool]}).json()["status"] == "imported"
    endpoint = f"{base}/{tool}/prepare"
    params = {"tool_kind": "kmeans", "columns": "x,y", "clusters": 3}
    request = {"dry_run": True, "output_path": "out.json", "parameters": params}
    result = client.post(endpoint, json=request).json()
    assert result["command"][-4:] == ["--clusters", "3", "--columns", "x,y"]
    monkeypatch.setattr(service_bridge, "_runtime_workspace", lambda paths: "demo")

    def preview(options):
        return service_bridge.bridge_request({
            "operation": "action", "route": "tool",
            "value": f"check:{tool} " + json.dumps(options),
        }, tmp_path)

    plan = preview({**params, "output_path": "out.json"})
    assert plan["ok"] and plan["data"]["dry_run"] and plan["data"]["status"] == "prepared"
    assert "command" not in plan["data"] and str(tmp_path) not in str(plan)
    for bad in ({"clusters": True}, {"clusters": 1}, {"tool_kind": "anova"},
                {"tool_kind": "time-series"}, {"columns": "x,x"}, {"seed": 42}):
        options = {**params, **bad}
        assert client.post(endpoint, json={**request, "parameters": options}).status_code == 422
        assert not preview(options)["ok"]
    assert not preview({"input_path": "../../../outside"})["ok"]
    assert not preview([])["ok"]
    assert not (tmp_path / "workspaces/demo/out.json").exists()
    for invalid in ({"clusters": 3}, {"input_path": "../../../private-name"}):
        response = client.post(endpoint, json={**request, **invalid})
        assert response.status_code == 422
        assert "private-name" not in response.text and str(tmp_path) not in response.text


def test_chat_rejects_wrong_workspace_and_mode_types_before_calling_runtime(client):
    for extra in ({"workspace_id": []}, {"workspace_id": True}, {"agent_mode": 0}):
        result = client.post("/api/v1/chat", json={"message": "test", **extra})
        assert result.status_code == 400
    with client.websocket_connect("/ws/chat") as socket:
        for extra in ({"workspace_id": {}}, {"agent_mode": False}):
            socket.send_json({"message": "test", **extra})
            assert socket.receive_json()["type"] == "error"


@pytest.mark.parametrize(("key", "bad"), [
    ("max_tokens", 1.5), ("max_tokens", False), ("temperature", 2.1),
    ("top_p", 0), ("timeout", "nan"), ("timeout", -1), ("api_format", "unknown"),
    ("model", []), ("base_url", False), ("headers", {"field": []}),
])
def test_web_provider_options_reject_invalid_edits(client, key, bad):
    url = "/api/v1/llm/providers"
    options = {"provider": "sample", "max_tokens": 200, "temperature": 0, "top_p": 0.85}
    assert client.post(url, json=options).status_code == 200
    invalid = client.post(url, json={"provider": "sample", key: bad})
    assert invalid.status_code == 422 and invalid.json()["error"]["code"] == "invalid_provider_options"
    current = client.get(url).json()["providers"][0]
    assert all(current[name] == value for name, value in options.items())


def test_web_config_conflict_advises_reload(client, monkeypatch):
    from core.config_center import ConfigCenter, ConfigConflictError

    def conflict(self):
        raise ConfigConflictError("Reload and retry")

    monkeypatch.setattr(ConfigCenter, "save", conflict)
    response = client.post("/api/v1/llm/providers", json={"provider": "sample", "max_tokens": 100})
    assert response.status_code == 409 and response.json()["error"]["code"] == "config_conflict"
    assert not client.get("/api/v1/llm/providers").json()["providers"]


def test_experience_delete_requires_explicit_matching_confirmation(client):
    assert client.post("/api/v1/workspaces", json={"id": "demo"}).status_code == 200
    url = "/api/v1/workspaces/demo/experiences"
    item = client.post(
        url, json={"scope": "workspace", "title": "Sample", "summary": "Local test"}
    ).json()
    target = f"{url}/{item['id']}"
    for extra in ({}, {"confirm": "other"}):
        rejected = client.request("DELETE", target, json={"scope": "workspace", **extra})
        assert rejected.status_code == 400
        assert rejected.json()["error"]["code"] == "confirmation_mismatch"
    assert client.get(target).status_code == 200
    deleted = client.request(
        "DELETE", target, json={"scope": "workspace", "confirm": item["id"]}
    )
    assert deleted.json()["status"] == "deleted"
    assert client.get(url).json() == []


def test_log_picker_skips_history_and_invalid_writes_leave_no_file(client, monkeypatch):
    from core.logs.session import ApplicationLogManager

    url = "/api/v1/logs"
    for body in ({"message": " "}, {"message": [1]}, {"message": "ok", "session_id": "bad id"}):
        assert client.post(url, json=body).status_code == 400
    written = client.post(url, json={"message": "first"}).json()
    listing = client.get(url).json()
    assert len(listing) == 1 and listing[0]["entry_count"] > 0
    assert "first" in client.get(url + "/" + written["file"]).json()["content"]

    def unexpected_read(*args):
        pytest.fail("the picker must not parse log history")

    monkeypatch.setattr(ApplicationLogManager, "_iter_entries", unexpected_read)
    assert client.get(url, params={"names_only": True}).json() == [{"file": written["file"]}]


def test_self_evolution_list(client):
    """Test GET /api/v1/self-evolution returns a list."""
    response = client.get("/api/v1/self-evolution")
    assert response.status_code == 200
    assert isinstance(response.json(), list)


def test_self_evolution_generate_missing_params(client):
    """Test POST /api/v1/self-evolution/generate with missing params returns error."""
    response = client.post("/api/v1/self-evolution/generate", json={})
    assert response.status_code == 400
    data = response.json()
    assert data["ok"] is False
    assert data["data"] is None
    assert data["error"]["code"] == "invalid_self_evolution_request"
    assert data["request_id"]


def test_self_evolution_generate_with_params(client):
    """Test POST /api/v1/self-evolution/generate with valid params."""
    response = client.post(
        "/api/v1/self-evolution/generate",
        json={
            "instruction": "test instruction",
            "type": "markdown",
        },
    )
    assert response.status_code == 200
    assert response.json()["status"] == "pending"


def test_online_paper_validation_returns_http_400(client):
    response = client.get(
        "/api/v1/papers/search",
        params={"q": "evidence", "source": "pubmed", "limit": 0},
    )

    assert response.status_code == 400
    assert response.json()["error"]["code"] == "invalid_paper_request"


def test_experience_export_writes_managed_file_and_returns_metadata(client, tmp_path):
    assert (
        client.post(
            "/api/v1/workspaces",
            json={"id": "export-study", "name": "Export Study"},
        ).status_code
        == 200
    )
    assert (
        client.post(
            "/api/v1/workspaces/export-study/experiences",
            json={
                "scope": "workspace",
                "title": "Reusable method",
                "summary": "Verified export content",
                "tags": ["verified"],
            },
        ).status_code
        == 200
    )

    response = client.post(
        "/api/v1/workspaces/export-study/experiences/export",
        json={"format": "json", "include_general": True},
    )

    assert response.status_code == 200
    payload = response.json()
    assert payload["status"] == "exported"
    assert payload["format"] == "json"
    output_path = Path(payload["path"])
    assert output_path == tmp_path / ".supermedicine" / "exports" / (
        "export-study-experiences.json"
    )
    assert output_path.is_file()
    assert "Verified export content" in output_path.read_text(encoding="utf-8")
    assert payload["size_bytes"] == output_path.stat().st_size


def test_self_evolution_get_not_found(client):
    """Test GET /api/v1/self-evolution/{id} with invalid ID returns error."""
    response = client.get("/api/v1/self-evolution/nonexistent")
    assert response.status_code == 404
    data = response.json()
    assert data["ok"] is False
    assert data["error"]["code"] == "artifact_not_found"


def test_self_evolution_delete_not_found(client):
    """Test DELETE /api/v1/self-evolution/{id} with invalid ID returns error."""
    response = client.delete("/api/v1/self-evolution/nonexistent")
    assert response.status_code == 404
    data = response.json()
    assert data["ok"] is False
    assert data["error"]["code"] == "artifact_not_found"


@pytest.mark.parametrize(
    "encoded_id",
    [
        "%2E%2E%5Coutside",
        "%2E%2E",
        "C%3Aoutside",
    ],
)
def test_self_evolution_get_rejects_unsafe_artifact_id(
    client, tmp_path, monkeypatch, encoded_id
):
    monkeypatch.chdir(tmp_path)
    (tmp_path / "self_evolution").mkdir()
    outside = tmp_path / "outside.json"
    outside.write_text('{"secret": true}', encoding="utf-8")

    response = client.get(f"/api/v1/self-evolution/{encoded_id}")

    assert response.status_code == 400
    assert response.json()["error"]["code"] == "invalid_artifact_id"
    assert outside.read_text(encoding="utf-8") == '{"secret": true}'


def test_self_evolution_delete_rejects_windows_traversal_without_deleting(
    client, tmp_path, monkeypatch
):
    monkeypatch.chdir(tmp_path)
    (tmp_path / "self_evolution").mkdir()
    outside = tmp_path / "outside.json"
    outside.write_text('{"keep": true}', encoding="utf-8")

    response = client.delete("/api/v1/self-evolution/%2E%2E%5Coutside")

    assert response.status_code == 400
    assert response.json()["error"]["code"] == "invalid_artifact_id"
    assert outside.exists()


def test_multi_agent_api_views_and_toggles_persisted_state(
    client, tmp_path, monkeypatch
):
    monkeypatch.chdir(tmp_path)

    assert client.get("/api/v1/multi-agent").json() == {"enabled": False}
    response = client.post("/api/v1/multi-agent", json={"enabled": True})

    assert response.status_code == 200
    assert response.json() == {"enabled": True}
    assert client.get("/api/v1/multi-agent").json() == {"enabled": True}

    frontend = Path(__file__).resolve().parents[1] / "core" / "web" / "frontend"
    assert 'id="multi-agent-enabled"' in (frontend / "index.html").read_text(
        encoding="utf-8"
    )
    app_js = (frontend / "app.js").read_text(encoding="utf-8")
    assert '"/api/v1/multi-agent"' in app_js
    assert "btn-set-multi-agent" in app_js


def test_frontend_reloads_selected_workspace_pages_and_syncs_permission_mode():
    frontend = Path(__file__).resolve().parents[1] / "core" / "web" / "frontend"
    app_js = (frontend / "app.js").read_text(encoding="utf-8")

    assert "if (wsId) loadPapers(wsId);" in app_js
    assert "if (wsId) loadExperiences(wsId);" in app_js
    assert "if (wsId) loadTools(wsId);" in app_js
    # A delayed response must not replace a pending change to the selected mode.
    assert "if (modeSelect && data.mode && !permissionDraft) modeSelect.value = data.mode;" in app_js
    assert "permissionDraft = true;" in app_js
    assert 'if (byId("permission-mode-select").value === mode) permissionDraft = false;' in app_js


def test_frontend_keeps_function_buttons_visible_and_readable():
    frontend = Path(__file__).resolve().parents[1] / "core" / "web" / "frontend"
    index_html = (frontend / "index.html").read_text(encoding="utf-8")
    style_css = (frontend / "style.css").read_text(encoding="utf-8")

    assert 'class="toolbar tools-toolbar"' in index_html
    assert 'class="data-table self-evolution-table"' in index_html
    assert "white-space: nowrap;" in style_css
    assert ".form-group input[type=\"search\"]" in style_css
    assert ".tools-toolbar" in style_css
    assert ".self-evolution-table td:last-child .btn" in style_css
    assert "#experiment-list .data-table td:last-child" in style_css
    assert "@media (min-width: 769px) and (max-height: 760px)" in style_css


def test_diagnose_all(client):
    """Test GET /api/v1/diagnose returns all diagnostics."""
    response = client.get("/api/v1/diagnose")
    assert response.status_code == 200
    data = response.json()
    assert isinstance(data, dict)
    assert "config" in data or "error" in data


def test_status_reports_shared_required_runtime_health(client):
    response = client.get("/api/v1/status")

    assert response.status_code == 200
    runtime = response.json()["required_runtime"]
    assert runtime["harness"]["required"] is True
    assert runtime["rag"]["disable_supported"] is False
    assert runtime["agents"]["multi_available"] is True


def test_diagnose_config(client):
    """Test GET /api/v1/diagnose/config returns config diagnostics."""
    response = client.get("/api/v1/diagnose/config")
    assert response.status_code == 200
    data = response.json()
    assert isinstance(data, dict)


def test_diagnose_llm(client):
    """Test GET /api/v1/diagnose/llm returns LLM diagnostics."""
    response = client.get("/api/v1/diagnose/llm")
    assert response.status_code == 200
    data = response.json()
    assert isinstance(data, dict)


def test_diagnose_install(client):
    """Test GET /api/v1/diagnose/install returns install diagnostics."""
    response = client.get("/api/v1/diagnose/install")
    assert response.status_code == 200
    data = response.json()
    assert isinstance(data, dict)
    assert "audit" in data or "error" in data
    assert data["database"]["persistence"] == "required"
    assert data["database"]["ephemeral_fallback"] is False
    assert data["checked_at"]
    assert set(data["checks"]) == {
        "entrypoints",
        "runtime",
        "data_root",
        "installation",
    }


def test_diagnose_install_recognizes_frozen_standalone_runtime(client, monkeypatch):
    monkeypatch.setattr("core.web.routes.sys.frozen", True, raising=False)

    response = client.get("/api/v1/diagnose/install")

    assert response.status_code == 200
    data = response.json()
    assert data["mode"] == "release"
    assert data["checks"]["entrypoints"]["ok"] is True
    assert data["checks"]["installation"] == {
        "ok": True,
        "label": "安装记录或源码工作区",
        "detail": "standalone executable",
    }


def test_central_settings_are_visible_and_log_limit_is_persisted(client):
    response = client.get("/api/v1/settings")
    assert response.status_code == 200
    data = response.json()
    assert data["application_log"]["max_total_bytes"] == 1024**3
    assert {
        "application_log",
        "agents",
        "multi_agent",
        "permission",
        "rag",
        "experiment_guide",
        "llm",
    } <= set(data)

    updated = client.post(
        "/api/v1/settings/application-log",
        json={"max_total_bytes": 2 * 1024 * 1024},
    )
    assert updated.status_code == 200
    assert updated.json()["max_total_bytes"] == 2 * 1024 * 1024


def test_shutdown_requires_a_real_server_controller(client):
    response = client.post("/api/v1/shutdown")

    assert response.status_code == 503
    assert response.json()["error"]["code"] == "shutdown_unavailable"


def test_shutdown_invokes_the_injected_server_controller():
    from core.web.server import create_app

    requested = []
    client = TestClient(create_app(shutdown_callback=lambda: requested.append(True)))

    response = client.post("/api/v1/shutdown")

    assert response.status_code == 200
    assert response.json()["status"] == "closing"
    assert requested == [True]


def test_web_routes_delegate_status_and_diagnostics_to_application_services():
    routes_source = (
        Path(__file__)
        .resolve()
        .parents[1]
        .joinpath("core", "web", "routes.py")
        .read_text(encoding="utf-8")
    )
    assert "runtime.get_cli()" not in routes_source
    assert "Path.cwd()" not in routes_source
    assert '.system_diagnostics()' in routes_source
    assert '.application_status()' in routes_source


def test_chat_missing_message_returns_http_client_error(client):
    response = client.post("/api/v1/chat", json={})

    assert response.status_code == 400
    assert response.json()["error"]["code"] == "message_required"


def test_websocket_chat_accepts_real_connection_and_validates_empty_message(client):
    with client.websocket_connect("/ws/chat") as websocket:
        websocket.send_json({})
        assert websocket.receive_json() == {
            "type": "error",
            "content": "No message provided",
        }


def test_unexpected_api_failure_returns_http_server_error(monkeypatch):
    monkeypatch.setattr(
        "core.services.research.WorkspaceManager.list_workspaces",
        lambda self: (_ for _ in ()).throw(RuntimeError("workspace backend failed")),
    )
    from core.web.server import create_app

    response = TestClient(create_app()).get("/api/v1/workspaces")

    assert response.status_code == 500
    assert response.json()["error"]["code"] == "internal_error"
    assert "workspace backend failed" not in response.text


def test_llm_provider_list_uses_frontend_provider_schema(monkeypatch):
    from core.services import ServiceResult

    class FakeLLMService:
        def __init__(
            self, project_root, *, resource_root=None, config_path=None
        ):
            pass

        def list_providers(self):
            return ServiceResult.success(
                {
                    "current_provider": "openai",
                    "last_provider": "anthropic",
                    "providers": {
                        "openai": {
                            "api_format": "openai",
                            "base_url": "https://api.openai.com/v1",
                            "api_key": "<redacted>",
                            "model": "gpt-test",
                            "timeout": 60.0,
                            "headers": {},
                        },
                        "anthropic": {
                            "provider": "anthropic",
                            "api_format": "anthropic",
                            "base_url": "https://api.anthropic.com",
                            "api_key": "<redacted>",
                            "model": "claude-test",
                            "timeout": 30.0,
                            "headers": {},
                        },
                    },
                }
            )

    from core.web.server import create_app

    monkeypatch.setattr("core.web.server.LLMService", FakeLLMService)

    response = TestClient(create_app()).get("/api/v1/llm/providers")

    assert response.status_code == 200
    assert response.json() == {
        "current_provider": "openai",
        "last_provider": "anthropic",
        "providers": [
            {
                "provider": "openai",
                "api_format": "openai",
                "base_url": "https://api.openai.com/v1",
                "api_key": "<redacted>",
                "model": "gpt-test",
                "timeout": 60.0,
                "headers": {},
                "current": True,
            },
            {
                "provider": "anthropic",
                "api_format": "anthropic",
                "base_url": "https://api.anthropic.com",
                "api_key": "<redacted>",
                "model": "claude-test",
                "timeout": 30.0,
                "headers": {},
                "current": False,
            },
        ],
    }


def test_experiment_detail_endpoint_returns_persisted_session_details(monkeypatch):
    from core.services import ServiceResult

    class FakeExperimentToolService:
        def __init__(
            self, project_root, *, resource_root=None, config_path=None
        ):
            pass

        def show_experiment(self, session_file):
            return ServiceResult.success(
                {
                    "session_file": session_file,
                    "status": "in_progress",
                    "current_step": {"step_id": "sample_preparation"},
                    "session": {
                        "records": {
                            "sample_preparation": {
                                "user_input": {"sample_id": "S1"},
                                "outputs": {"sample_record": "ready"},
                                "calculation_results": [],
                            }
                        }
                    },
                }
            )

    from core.web.server import create_app

    monkeypatch.setattr(
        "core.web.server.ExperimentToolService", FakeExperimentToolService
    )

    response = TestClient(create_app()).get(
        "/api/v1/experiments",
        params={"session_file": ".supermedicine/experiments/wb-session.json"},
    )

    assert response.status_code == 200
    data = response.json()
    assert data["current_step"]["step_id"] == "sample_preparation"
    record = data["session"]["records"]["sample_preparation"]
    assert record["user_input"] == {"sample_id": "S1"}
    assert record["outputs"] == {"sample_record": "ready"}


def test_experiment_detail_rejects_files_outside_session_storage(monkeypatch):
    class FakeCLI:
        def experiment_show(self, session_file):
            raise AssertionError("out-of-root session must not reach the CLI")

    monkeypatch.setattr("cli_entry.CLI", FakeCLI)
    from core.web.server import create_app

    response = TestClient(create_app()).get(
        "/api/v1/experiments",
        params={"session_file": "../private-config.json"},
    )

    assert response.status_code == 400
    assert response.json()["error"]["code"] == "request_error"


def test_frontend_experiment_detail_button_fetches_real_session():
    app_js = (
        Path(__file__)
        .resolve()
        .parents[1]
        .joinpath("core", "web", "frontend", "app.js")
        .read_text(encoding="utf-8")
    )

    assert '"/api/v1/experiments?session_file="' in app_js
    assert "showExperimentDetails" in app_js
    assert "可扩展为展示实验详情" not in app_js


def test_paper_enrich_requires_explicit_confirmation(monkeypatch):
    """Web paper enrichment should preserve the explicit-confirm boundary."""

    from core.services import ServiceResult

    captured: dict[str, object] = {}

    class FakePaperRAGService:
        def __init__(self, project_root, *, config_path=None):
            pass

        def enrich_metadata(self, workspace_id, paper_id, *, confirm):
            captured["workspace_id"] = workspace_id
            captured["paper_id"] = paper_id
            captured["confirm_enrich"] = confirm
            return ServiceResult.success({"status": "ok"})

    from core.web.server import create_app

    monkeypatch.setattr("core.web.server.PaperRAGService", FakePaperRAGService)

    test_client = TestClient(create_app())

    response = test_client.post("/api/v1/workspaces/ws/papers/paper/enrich", json={})

    assert response.status_code == 200
    assert captured == {
        "workspace_id": "ws",
        "paper_id": "paper",
        "confirm_enrich": False,
    }


def test_frontend_actions_use_escaped_data_attributes_and_event_delegation():
    """User-controlled IDs must not be interpolated into executable handlers."""

    app_js = (
        Path(__file__)
        .resolve()
        .parents[1]
        .joinpath("core", "web", "frontend", "app.js")
        .read_text(encoding="utf-8")
    )

    assert "function escapeAttribute" in app_js
    assert "onclick=" not in app_js
    assert 'e.target.closest("[data-action]")' in app_js
    assert 'data-action=\\"delete-workspace\\"' in app_js
    assert 'data-action=\\"show-llm\\"' in app_js
    assert 'data-action=\\"view-artifact\\"' in app_js
    assert 'data-action=\\"delete-artifact\\"' in app_js
