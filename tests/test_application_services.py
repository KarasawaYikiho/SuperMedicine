from __future__ import annotations

import inspect
import json
from pathlib import Path

import pytest
import yaml


def test_service_result_success_has_stable_transport_shape():
    from core.services import ServiceResult

    result = ServiceResult.success(
        {"id": "trial-1"},
        request_id="request-1",
        meta={"service": "workspace"},
    )

    assert result.to_dict() == {
        "ok": True,
        "data": {"id": "trial-1"},
        "error": None,
        "request_id": "request-1",
        "meta": {"service": "workspace"},
    }


def test_service_result_failure_uses_stable_error_code():
    from core.services import ServiceResult

    result = ServiceResult.failure(
        "workspace_not_found",
        "Workspace does not exist",
        request_id="request-2",
        details={"workspace_id": "missing"},
    )

    assert result.ok is False
    assert result.to_dict() == {
        "ok": False,
        "data": None,
        "error": {
            "code": "workspace_not_found",
            "message": "Workspace does not exist",
            "details": {"workspace_id": "missing"},
        },
        "request_id": "request-2",
        "meta": {},
    }


def test_service_require_data_preserves_domain_exception_mapping():
    from core.paper_import.contracts import (
        MissingPaperSourceError,
        UnsupportedPaperFormatError,
    )
    from core.services import (
        ExperimentToolService,
        PaperRAGService,
        PermissionLogSystemService,
        ServiceResult,
        WorkspaceService,
    )
    from core.workspace import WorkspaceNotFoundError
    from permission.access_mode import FullAccessConfirmationRequired

    cases = (
        (WorkspaceService, "permission_denied", PermissionError),
        (WorkspaceService, "required_file_missing", FileNotFoundError),
        (WorkspaceService, "workspace_not_found", WorkspaceNotFoundError),
        (PaperRAGService, "unsupported_paper_format", UnsupportedPaperFormatError),
        (PaperRAGService, "paper_not_found", MissingPaperSourceError),
        (ExperimentToolService, "workspace_not_found", WorkspaceNotFoundError),
        (
            PermissionLogSystemService,
            "full_access_confirmation_required",
            FullAccessConfirmationRequired,
        ),
        (PaperRAGService, "paper_error", ValueError),
    )

    for service_type, code, exception_type in cases:
        signature = inspect.signature(service_type.require_data)
        assert tuple(signature.parameters) == ("result",)
        assert (
            signature.parameters["result"].kind
            is inspect.Parameter.POSITIONAL_OR_KEYWORD
        )
        with pytest.raises(exception_type, match="blocked"):
            service_type.require_data(ServiceResult.failure(code, "blocked"))


def test_workspace_service_owns_create_list_and_show(tmp_path):
    from core.services import WorkspaceService

    service = WorkspaceService(tmp_path)

    created = service.create("trial-1", name="Trial One", request_id="create-1")
    listed = service.list(request_id="list-1")
    shown = service.show("trial-1", request_id="show-1")

    assert created.ok is True
    assert created.data["name"] == "Trial One"
    assert listed.data == [shown.data]
    assert shown.data["metadata"]["display_name"] == "Trial One"
    assert created.meta == {"service": "workspace", "operation": "create"}


def test_workspace_service_delete_confirmation_failure_is_stable_and_audited(
    tmp_path, monkeypatch
):
    from core.services import WorkspaceService
    from permission.engine import PermissionEngine

    policies = tmp_path / ".supermedicine" / "policies"
    monkeypatch.setenv(
        "SM_CONFIG", str(tmp_path / ".supermedicine" / "config.yaml")
    )
    policies.mkdir(parents=True)
    policies.joinpath(PermissionEngine.DEFAULT_POLICY_FILENAME).write_text(
        yaml.safe_dump(
            {
                "agent_id": "delta",
                "role": "default",
                "permissions": {"allowed": [], "denied": []},
            }
        ),
        encoding="utf-8",
    )
    service = WorkspaceService(tmp_path)
    service.create("trial-1")

    result = service.delete("trial-1", confirm="wrong", request_id="delete-1")

    assert result.ok is False
    assert result.error.code == "confirmation_mismatch"
    audit_path = policies / "audit.jsonl"
    entry = json.loads(audit_path.read_text(encoding="utf-8").splitlines()[-1])
    assert entry["action"] == "workspace.delete"
    assert entry["result"] == "cancelled"


def test_llm_service_add_list_switch_share_one_result_contract(tmp_path):
    from core.services import LLMService

    service = LLMService(tmp_path)
    added = service.add_provider(
        "openai",
        {
            "base_url": "https://openai.test/v1",
            "api_key": "sk-service-secret",
            "model": "gpt-test",
        },
        set_current=True,
        request_id="llm-add-1",
    )
    listed = service.list_providers(request_id="llm-list-1")
    switched = service.switch_provider("openai", request_id="llm-switch-1")

    assert added.ok is True
    assert switched.ok is True
    assert listed.data["current_provider"] == "openai"
    assert listed.data["providers"]["openai"]["api_key"] == "[REDACTED]"
    assert "sk-service-secret" not in str(added.to_dict())
    assert listed.meta == {"service": "llm", "operation": "list_providers"}


def test_llm_service_failure_preserves_manager_error_code(tmp_path):
    from core.services import LLMService

    result = LLMService(tmp_path).switch_provider("missing")

    assert result.ok is False
    assert result.error.code == "provider_not_found"
    assert result.to_dict()["error"]["details"]["provider"] == "missing"


def test_paper_rag_service_owns_import_list_show_and_edit(tmp_path):
    from core.services import PaperRAGService, WorkspaceService

    WorkspaceService(tmp_path).create("paper-study")
    source = tmp_path / "source.md"
    source.write_text("# Service paper\n", encoding="utf-8")
    service = PaperRAGService(tmp_path)

    imported = service.import_paper(
        "paper-study",
        source,
        metadata={"title": "Original", "tags": ["draft"]},
        request_id="paper-import-1",
    )
    paper_id = imported.data["metadata"]["id"]
    listed = service.list_papers("paper-study")
    shown = service.show_paper("paper-study", paper_id)
    edited = service.edit_metadata(
        "paper-study", paper_id, {"title": "Edited", "tags": ["ready"]}
    )

    assert imported.ok is True
    assert listed.data == [shown.data]
    assert shown.data["title"] == "Original"
    assert edited.data["title"] == "Edited"
    assert edited.data["tags"] == ["ready"]
    assert imported.meta == {"service": "paper_rag", "operation": "import_paper"}


def test_paper_rag_service_missing_paper_has_stable_error(tmp_path):
    from core.services import PaperRAGService, WorkspaceService

    WorkspaceService(tmp_path).create("paper-study")

    result = PaperRAGService(tmp_path).show_paper(
        "paper-study", "missing", request_id="paper-show-1"
    )

    assert result.ok is False
    assert result.error.code == "paper_not_found"
    assert result.request_id == "paper-show-1"
    assert result.error.details == {
        "workspace_id": "paper-study",
        "paper_id": "missing",
    }


def test_paper_rag_service_enrichment_requires_confirmation(tmp_path):
    from core.services import PaperRAGService, WorkspaceService

    WorkspaceService(tmp_path).create("paper-study")
    source = tmp_path / "source.md"
    source.write_text("# Service paper\n", encoding="utf-8")
    service = PaperRAGService(tmp_path)
    imported = service.import_paper("paper-study", source)
    paper_id = imported.data["metadata"]["id"]

    result = service.enrich_metadata("paper-study", paper_id, confirm=False)

    assert result.ok is True
    assert result.data["status"] == "skipped"
    assert result.data["applied_fields"] == []
    assert result.data["metadata"]["id"] == paper_id


def test_experiment_tool_service_owns_tool_initialization_and_listing(tmp_path):
    from core.services import ExperimentToolService

    service = ExperimentToolService(tmp_path)
    initialized = service.initialize_tools("trial-1", request_id="tool-init-1")
    listed = service.list_tools("trial-1", request_id="tool-list-1")

    assert initialized.ok is True
    assert initialized.data["status"] == "initialized"
    assert listed.data == {"python": [], "r": []}
    assert listed.meta == {
        "service": "experiment_tool",
        "operation": "list_tools",
    }


def test_experiment_tool_service_invalid_language_has_stable_error(tmp_path):
    from core.services import ExperimentToolService

    result = ExperimentToolService(tmp_path).scan_tools("julia")

    assert result.ok is False
    assert result.error.code == "invalid_tool_language"


def test_experiment_tool_service_owns_experiment_start_and_show(tmp_path):
    from core.services import ExperimentToolService

    service = ExperimentToolService(tmp_path)
    started = service.start_experiment(
        "wb", session_id="service-session", request_id="experiment-start-1"
    )
    shown = service.show_experiment(started.data["session_file"])

    assert started.ok is True
    assert started.data["session"]["session_id"] == "service-session"
    assert shown.data["current_step"]["step_id"] == "sample_preparation"
    assert started.meta == {
        "service": "experiment_tool",
        "operation": "start_experiment",
    }


def test_experiment_tool_service_missing_session_has_stable_error(tmp_path):
    from core.services import ExperimentToolService

    result = ExperimentToolService(tmp_path).show_experiment(tmp_path / "missing.json")

    assert result.ok is False
    assert result.error.code == "experiment_session_not_found"


def test_experience_evolution_service_owns_confirm_list_and_view(tmp_path):
    from core.services import ExperienceEvolutionService, WorkspaceService

    WorkspaceService(tmp_path).create("trial-1")
    service = ExperienceEvolutionService(tmp_path)
    added = service.add_experience(
        "trial-1",
        "workspace",
        "Useful method",
        "A concise reusable method.",
        confirm=True,
    )
    listed = service.list_experiences("trial-1")
    viewed = service.view_experience(added.data["id"], "trial-1")

    assert added.ok is True
    assert listed.data == [viewed.data]
    assert added.meta == {
        "service": "experience_evolution",
        "operation": "add_experience",
    }


def test_experience_evolution_service_requires_explicit_confirmation(tmp_path):
    from core.services import ExperienceEvolutionService, WorkspaceService

    WorkspaceService(tmp_path).create("trial-1")
    result = ExperienceEvolutionService(tmp_path).add_experience(
        "trial-1", "workspace", "Title", "Summary", confirm=False
    )

    assert result.ok is False
    assert result.error.code == "confirmation_required"


def test_permission_log_system_service_owns_permission_state(tmp_path):
    from core.services import PermissionLogSystemService

    service = PermissionLogSystemService(tmp_path)
    changed = service.set_permission_mode("conservative")
    current = service.permission_status()

    assert changed.ok is True
    assert current.data["mode"] == "conservative"
    assert current.meta == {
        "service": "permission_log_system",
        "operation": "permission_status",
    }


def test_permission_log_system_service_owns_log_write_and_list(tmp_path):
    from core.services import PermissionLogSystemService

    service = PermissionLogSystemService(tmp_path)
    written = service.write_log("service log", session_id="service-session")
    listed = service.list_logs()

    assert written.ok is True
    assert listed.data[0]["file"].startswith("supermedicine-")
    assert listed.data[0]["file"].endswith(".log")
    shown = service.show_log(listed.data[0]["file"])
    assert shown.ok is True
    assert any(
        entry["message"] == "service log"
        for entry in shown.data["entries"]
    )


def test_log_receipt_does_not_read_back_launch_history(tmp_path, monkeypatch):
    from core.services import PermissionLogSystemService
    service = PermissionLogSystemService(tmp_path)

    def unexpected_read(*args):
        raise AssertionError("a receipt must not read the entire launch log")

    monkeypatch.setattr(service.logs, "show", unexpected_read)
    result = service.write_log("fixture", receipt_only=True)
    assert result.ok and list(result.data) == ["file"]
    assert result.data["file"].endswith(".log")


def test_manual_log_session_filter_survives_new_launch_and_bounds_tail(tmp_path):
    from core.services import PermissionLogSystemService

    service = PermissionLogSystemService(tmp_path)
    for message, session in (("first", "trial_A"), ("second", "trial_A"), ("other", "trial-a")):
        assert service.write_log(message, session_id=session).ok
    snapshot = service.follow_log_snapshot(session_id="trial_A", max_entries=1).data
    assert snapshot["entry_count"] == 2
    assert [item["message"] for item in snapshot["entries"]] == ["second"]
    assert service.log_storage(session_id="trial_A").data["current_file"].endswith(snapshot["file"])
    assert service.list_log_entries(session_id="unknown").data == []
    assert service.follow_log_snapshot(session_id="unknown").data["file"] is None


def test_service_log_write_keeps_the_active_interface_surface(tmp_path):
    from core.logs.session import ApplicationLogManager
    from core.services import PermissionLogSystemService

    manager = ApplicationLogManager(tmp_path)
    session = manager.start(surface="CLI", command="log", continuous=False)
    try:
        result = PermissionLogSystemService(tmp_path).write_log("from CLI")
    finally:
        session.stop()

    assert result.ok is True
    entry = next(
        item for item in result.data["entries"] if item["message"] == "from CLI"
    )
    assert entry["surface"] == "CLI"


def test_permission_log_system_service_owns_multi_agent_switch(tmp_path):
    from core.services import PermissionLogSystemService

    service = PermissionLogSystemService(tmp_path)

    assert service.multi_agent_status().data == {"enabled": False}
    assert service.set_multi_agent_enabled(True).data == {"enabled": True}
    assert PermissionLogSystemService(tmp_path).multi_agent_status().data == {
        "enabled": True
    }


def test_services_share_sm_config_outside_project_tree(tmp_path, monkeypatch):
    from core.services import (
        ExperimentToolService,
        LLMService,
        PermissionLogSystemService,
    )

    project = tmp_path / "project"
    external_config = tmp_path / "runtime-state" / "config.yaml"
    monkeypatch.setenv("SM_CONFIG", str(external_config))

    PermissionLogSystemService(project).set_multi_agent_enabled(True)
    assert LLMService(project).config.config_path == external_config
    assert ExperimentToolService(project).config_path == external_config
    assert PermissionLogSystemService(project).multi_agent_status().data == {
        "enabled": True
    }
    written = PermissionLogSystemService(project).write_log(
        "external runtime log", session_id="external-state"
    )
    started = ExperimentToolService(project).start_experiment(
        "wb", session_id="external-state"
    )
    assert written.ok is True
    assert started.ok is True
    assert Path(started.data["session_file"]).is_relative_to(
        external_config.parent / "experiments"
    )
    log_files = list((external_config.parent / "logs").glob("supermedicine-*.log"))
    assert log_files
    log_text = "\n".join(path.read_text(encoding="utf-8") for path in log_files)
    assert "external runtime log" in log_text
    assert '"session_id": "external-state"' in log_text
    assert not (project / ".supermedicine" / "config.yaml").exists()


def test_evolution_recommendations_use_config_state_but_outputs_stay_in_project(
    tmp_path, monkeypatch
):
    from core.services import ExperienceEvolutionService

    project = tmp_path / "project"
    external_config = tmp_path / "runtime-state" / "config.yaml"
    monkeypatch.setenv("SM_CONFIG", str(external_config))
    service = ExperienceEvolutionService(project)

    queued = service.recommend_evolution("Summarize reusable workflow")

    assert queued.ok is True
    queue_path = (
        external_config.parent
        / "self-evolution"
        / "recommendations"
        / f"{queued.data['id']}.json"
    )
    assert queue_path.is_file()
    assert queued.data["output"].startswith("self_evolution/generated/")
    assert not (project / "self_evolution" / f"{queued.data['id']}.json").exists()


def test_evolution_queue_is_typed_and_confirmed_once(tmp_path, monkeypatch):
    from concurrent.futures import ThreadPoolExecutor
    from core.services import ExperienceEvolutionService

    config = tmp_path / "state" / "config.yaml"
    service = ExperienceEvolutionService(tmp_path, config_path=config)
    kinds = {"markdown": ".md", "python_tool": ".py", "r_tool": ".R"}
    records = [service.recommend_evolution("Format an example", artifact_type=k).data for k in kinds]
    assert len({r["id"] for r in records}) == len(kinds)
    assert all(r["output"].endswith(kinds[r["type"]]) for r in records)
    assert not (tmp_path / "self_evolution").exists()
    queue = config.parent / "self-evolution" / "recommendations"
    (queue / "corrupt.json").write_text("[]", encoding="utf-8")
    assert len(service.list_evolution_artifacts().data) == 3
    assert not service.recommend_evolution("api_key=not-a-real-key").ok
    assert not service.recommend_evolution(["invalid"]).ok
    key = records[1]["id"]
    calls = []

    def generate(**kwargs):
        calls.append(kwargs)
        return {"status": "success"}

    monkeypatch.setattr(type(service.evolution), "generate", staticmethod(generate))

    def confirm(_):
        return ExperienceEvolutionService(tmp_path, config_path=config).confirm_evolution(key)

    with ThreadPoolExecutor(max_workers=4) as pool:
        responses = list(pool.map(confirm, range(8)))
    assert all(r.ok and r.data["status"] == "success" for r in responses)
    assert len(calls) == 1 and calls[0]["access_mode"] == "sandbox" and calls[0]["confirmed"]
    assert calls[0]["output_path"] == records[1]["output"]
    assert service.delete_evolution_artifact(key).ok
    assert not service.confirm_evolution(key).ok
    assert len(calls) == 1


def test_dialog_summaries_are_serialized_per_session(tmp_path):
    from concurrent.futures import ThreadPoolExecutor
    from core.dialog_history import DialogHistoryStore
    from core.services import WorkspaceService

    WorkspaceService(tmp_path).create("trial-1")
    store = DialogHistoryStore(tmp_path)
    for name in ("other:stream", "..", "nested/name", "bad\0id"):
        with pytest.raises(ValueError):
            store.history_path("trial-1", name)

    def write(index):
        store.append_event("trial-1", event="done", summary=str(index))

    with ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(write, range(12)))
    assert sorted(int(e.summary) for e in store.load_events("trial-1")) == list(range(12))


def test_agent_harness_service_owns_dialog_history(tmp_path):
    from core.services import AgentHarnessService, WorkspaceService

    WorkspaceService(tmp_path).create("trial-1")
    service = AgentHarnessService(tmp_path)
    appended = service.append_dialog_event(
        "trial-1", event="task_completed", summary="Safe summary"
    )
    listed = service.list_dialog_events("trial-1")

    assert appended.ok is True
    assert listed.data == [appended.data]
    assert listed.meta == {
        "service": "agent_harness",
        "operation": "list_dialog_events",
    }
