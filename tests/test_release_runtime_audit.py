"""Regression checks for state, consent and evidence across runtime boundaries."""

from __future__ import annotations

import json
from pathlib import Path
import shutil

import pytest
import yaml

from agents.checkpoint import CheckpointManager
from cli.parser import main as cli_main
from core.config_center import ConfigCenter
from core.experience import ExperienceRecord, ExperienceValidationError
from core.kernel.plugins import select_plugin_action
from core.llm_manager import LLMConfigManager
from core.llm_providers.base import ConfiguredLLMClient
from core.logs.report import LogReportError, LogReportStore
from core.logs.session import ACTIVE_LOG_ENV, ApplicationLogManager
from core.operation_guard import DangerousOperationDenied, authorize_dangerous_operation
from core.paper_import.online import OnlinePaperClient, OnlinePaperError
from core.path_safety import ProtectedPathError
from core.runtime_capabilities import required_runtime_snapshot
from core.self_evolution import SelfEvolutionService
from core.services import ExperienceEvolutionService, PaperRAGService, WorkspaceService
from core.workspace import WorkspaceError, WorkspaceManager
from core.workspace_tools import ToolManifestError, WorkspaceToolService
from permission.access_mode import AccessModePolicy, FullAccessConfirmationRequired
from permission.engine import PermissionEngine, PermissionPolicyLoadError
from permission.policy import PermissionResult


@pytest.mark.parametrize("value", ["false", "true", 1])
def test_full_access_accepts_only_explicit_boolean_consent(tmp_path, value):
    policy = AccessModePolicy.conservative(tmp_path)
    config = ConfigCenter(tmp_path / "config.yaml")
    with pytest.raises(FullAccessConfirmationRequired):
        policy.switch_mode("full", explicit_confirmation=value)
    with pytest.raises(FullAccessConfirmationRequired):
        AccessModePolicy.full(tmp_path, explicit_confirmation=value)
    with pytest.raises(FullAccessConfirmationRequired):
        config.set_file_access_mode("full", explicit_confirmation=value)
    assert (
        policy.mode.value == config.get_file_access_config()["mode"] == "conservative"
    )


@pytest.mark.parametrize(
    "field", ["explicit_authorization", "risk_notice_acknowledged"]
)
def test_high_risk_confirmation_requires_two_booleans(tmp_path, field):
    engine = PermissionEngine(
        PermissionEngine.ensure_default_policy(tmp_path).parent,
        tmp_path / "audit.jsonl",
    )
    context = dict(
        access_mode="full",
        high_risk_operation=True,
        explicit_authorization=True,
        risk_notice_acknowledged=True,
    )
    context[field] = "false"
    assert engine.check("delta", "write", "record", context) == PermissionResult.DENIED


def test_operation_context_cannot_downgrade_a_destructive_request(tmp_path):
    engine = PermissionEngine(
        PermissionEngine.ensure_default_policy(tmp_path).parent,
        tmp_path / "audit.jsonl",
    )
    with pytest.raises(DangerousOperationDenied):
        authorize_dangerous_operation(
            permission_engine=engine,
            agent_id="delta",
            action="file.delete",
            path=tmp_path / "record",
            destructive=True,
            access_policy=AccessModePolicy.full(tmp_path, explicit_confirmation=True),
            context={
                "access_mode": "sandbox",
                "high_risk_operation": False,
                "explicit_authorization": True,
                "risk_notice_acknowledged": True,
            },
        )


@pytest.mark.parametrize("use_policy", [False, True])
def test_delete_operation_alone_protects_project_state(tmp_path, use_policy):
    engine = PermissionEngine(
        PermissionEngine.ensure_default_policy(tmp_path).parent,
        tmp_path / "audit.jsonl",
    )
    with pytest.raises(ProtectedPathError):
        authorize_dangerous_operation(
            permission_engine=engine,
            agent_id="delta",
            action="file.delete",
            project_root=tmp_path,
            path=tmp_path / ".supermedicine",
            file_operation="remove",
            access_policy=AccessModePolicy.conservative(tmp_path)
            if use_policy
            else None,
        )


@pytest.mark.parametrize(
    "kind, target",
    [
        ("r_tool", "generated/tool.py"),
        ("python_tool", "generated/tool.R"),
        ("python_tool", "generated/tool.md"),
    ],
)
def test_generated_tool_must_match_its_language(tmp_path, kind, target):
    result = SelfEvolutionService(tmp_path).confirm(
        artifact_type=kind, output_path=target, user_intent="Review"
    )
    assert result["status"] == "failed"
    assert not (tmp_path / target).exists()


def test_invalid_plugin_fallback_never_replaces_a_working_tool(tmp_path):
    tools = WorkspaceToolService(tmp_path)
    tools.initialize_tools("study")
    tools.add_builtin_tool("study", "python", "heatmap")
    installed = tools.tool_path("study", "python", "heatmap") / "tool.yaml"
    original = installed.read_bytes()
    source = tmp_path / "plugins" / "tools" / "heatmap"
    source.mkdir(parents=True)
    (source / "plugin.yaml").write_text(
        "name: heatmap\nlanguage: python\nentry: invalid.R\n", encoding="utf-8"
    )
    (source / "invalid.R").write_text("", encoding="utf-8")
    result = tools.import_scanned_tools("study", ["heatmap"], overwrite=True)
    assert result["status"] == "failed"
    assert installed.read_bytes() == original


@pytest.mark.parametrize("key", ["network_access", "external_api"])
def test_invalid_policy_flag_is_a_load_error(tmp_path, key):
    policy = {
        "agent_id": "test",
        "role": "reviewer",
        "permissions": {
            "allowed": [{"action": "*", "scope": "*"}],
            "hard_limits": {key: "false"},
        },
    }
    (tmp_path / "policy.yaml").write_text(yaml.safe_dump(policy), encoding="utf-8")
    with pytest.raises(PermissionPolicyLoadError):
        PermissionEngine(tmp_path, tmp_path / "audit.jsonl")


@pytest.mark.parametrize(
    "key, value",
    [
        ("max_file_size", -1),
        ("max_memory", True),
        ("max_execution_time", "30"),
    ],
)
def test_bad_numeric_policy_limits_do_not_disable_the_check(tmp_path, key, value):
    policy = {
        "agent_id": "test",
        "role": "reviewer",
        "permissions": {"hard_limits": {key: value}},
    }
    (tmp_path / "policy.yaml").write_text(yaml.safe_dump(policy), encoding="utf-8")
    with pytest.raises(PermissionPolicyLoadError):
        PermissionEngine(tmp_path, tmp_path / "audit.jsonl")


def test_log_report_rejects_broken_text_and_excessive_snapshots(tmp_path):
    store = LogReportStore(tmp_path, max_file_bytes=300)
    store.log_dir.mkdir(parents=True)
    path = store.log_dir / "session-review.json"
    path.write_bytes(b"\xff")
    with pytest.raises(LogReportError):
        store.show(path.name)
    path.write_text(
        json.dumps({"report_id": "a", "created_at": "b", "message": "v" * 350}),
        encoding="utf-8",
    )
    with pytest.raises(LogReportError, match="size limit"):
        store.show(path.name)


@pytest.mark.parametrize("attached", [False, True])
def test_cli_log_queries_do_not_create_or_echo_into_the_log_being_read(
    tmp_path, monkeypatch, capsys, attached
):
    state = tmp_path / "state"
    monkeypatch.setenv("SM_CONFIG", str(state / "config.yaml"))
    monkeypatch.delenv(ACTIVE_LOG_ENV, raising=False)
    manager = ApplicationLogManager(tmp_path, data_root=state)
    manager.log_dir.mkdir(parents=True)
    path = manager.log_dir / "supermedicine-20260101-000000.log"
    original = (
        b"[date] [INFO] [CLI] [session.test] audit-marker api_key=private-value\n"
    )
    path.write_bytes(original)
    if attached:
        monkeypatch.setenv(ACTIVE_LOG_ENV, str(path))

    cli_main(["log", "location"])
    assert path.name in json.loads(capsys.readouterr().err)["current_log_file"]
    cli_main(["log", "follow", "--iterations", "2", "--interval", "0"])
    output = capsys.readouterr().err
    assert output.count("audit-marker") == output.count("Follow: interval=") == 2
    assert "private-value" not in output
    for args in (
        ["list"],
        ["show", "--file", path.name],
        ["follow", "--once", "--session-id", "test"],
        ["follow", "--once", "--file", path.name],
    ):
        cli_main(["log", *args])
        output = capsys.readouterr().err
        assert "audit-marker" in output and "private-value" not in output
    assert list(manager.log_dir.iterdir()) == [path]
    assert path.read_bytes() == original


def test_workspace_deletion_rejects_unrelated_project_directories(tmp_path):
    manager = WorkspaceManager(tmp_path)
    manager.initialize_workspace("valid")
    original = tmp_path / "other"
    original.mkdir()
    with pytest.raises(WorkspaceError):
        manager.delete_workspace_atomic(original)
    assert original.is_dir()


@pytest.mark.parametrize(
    "field",
    ["confirmed", "overwrite", "full_access_confirmed", "risk_notice_acknowledged"],
)
def test_ambiguous_confirmations_never_write_or_replace(tmp_path, field):
    output = tmp_path / "generated" / "review.md"
    output.parent.mkdir()
    output.write_text("original", encoding="utf-8")
    flags = dict(
        confirmed=True,
        overwrite=True,
        full_access_confirmed=True,
        risk_notice_acknowledged=True,
    )
    flags[field] = "false"
    result = SelfEvolutionService(tmp_path).generate(
        user_intent="Review",
        artifact_type="markdown",
        output_path=output,
        access_mode="full",
        **flags,
    )
    assert result["status"] != "success"
    assert output.read_text(encoding="utf-8") == "original"


def test_unconfirmed_experience_does_not_enter_storage_or_generation(tmp_path):
    WorkspaceManager(tmp_path).initialize_workspace("trial")
    service = ExperienceEvolutionService(tmp_path)
    result = service.add_experience(
        "trial", "workspace", "note", "summary", confirm="false"
    )
    assert not result.ok and result.error.code == "confirmation_required"
    assert service.list_experiences("trial").data == []
    with pytest.raises(ExperienceValidationError):
        ExperienceRecord.from_dict(
            dict(scope="general", title="test", summary="demo", confirmed="false")
        )
    unconfirmed = ExperienceRecord("title", "summary", "general", confirmed=False)
    preview = service.evolution.preview(
        user_intent="Review",
        artifact_type="markdown",
        output_path="generated/review.md",
        experience_source=unconfirmed,
    )
    assert preview["status"] == "failed"


def test_research_operations_use_the_redirected_policy_and_audit(tmp_path):
    project = tmp_path / "project"
    config = tmp_path / "external" / "config.yaml"
    policies = config.parent / "policies"
    policies.mkdir(parents=True)
    (policies / "default.yaml").write_text(
        yaml.safe_dump(
            {
                "agent_id": "delta",
                "role": "admin",
                "permissions": {"denied": [{"action": "*", "scope": "*"}]},
            }
        ),
        encoding="utf-8",
    )
    WorkspaceManager(project).initialize_workspace("trial")
    paper = tmp_path / "note.md"
    paper.write_text("Sample document", encoding="utf-8")
    papers = PaperRAGService(project, config_path=config)
    imported = papers.import_paper("trial", paper)
    result = papers.enrich_metadata(
        "trial", imported.data["metadata"]["id"], confirm=True
    )
    assert result.ok and result.data["status"] == "denied"
    evolution = ExperienceEvolutionService(project, config_path=config)
    write = evolution.generate_evolution(
        instruction="Review",
        artifact_type="markdown",
        output="generated/review.md",
        confirmed=True,
    )
    assert write.data["status"] == "failed"
    assert not (project / "generated" / "review.md").exists()
    audit = (policies / "audit.jsonl").read_text(encoding="utf-8")
    assert "self_evolution.generate" in audit and "paper.enrich" in audit
    assert not (project / ".supermedicine" / "policies").exists()


def test_evolution_preview_and_failure_share_the_explicit_state_root(tmp_path):
    state = tmp_path / "external"
    project = tmp_path / "project"
    evolution = ExperienceEvolutionService(project, config_path=state / "config.yaml")
    for intent, status in [("Review", "preview"), ("", "failed")]:
        result = evolution.generate_evolution(
            instruction=intent, artifact_type="markdown", output="generated/review.md"
        )
        assert result.data["status"] == status
    audit = (state / "policies" / "audit.jsonl").read_text(encoding="utf-8")
    assert len(audit.splitlines()) == 2
    assert any((state / "logs").glob("*.log"))
    assert not (project / ".supermedicine" / "policies").exists()


def test_online_pubmed_preserves_mixed_title_and_collective_author():
    xml = """<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID>
    <Article><ArticleTitle>A <i>mixed</i> title</ArticleTitle>
    <AuthorList><Author><CollectiveName>Review Team</CollectiveName></Author></AuthorList>
    </Article></MedlineCitation></PubmedArticle></PubmedArticleSet>"""
    client = OnlinePaperClient(text_getter=lambda _: xml)
    paper = client.get("pubmed", "123")
    assert (paper.title, paper.authors) == ("A mixed title", ("Review Team",))
    with pytest.raises(OnlinePaperError):
        client.get("pubmed", "456")


def test_crossref_does_not_silently_import_a_different_doi():
    client = OnlinePaperClient(json_getter=lambda _: {"message": {"DOI": "10.1000/A"}})
    assert client.get("crossref", "10.1000/a").doi == "10.1000/A"
    with pytest.raises(OnlinePaperError):
        client.get("crossref", "10.1000/b")


def test_failed_reimport_preserves_previous_online_cache(tmp_path, monkeypatch):
    data = {"DOI": "10.1000/item", "title": ["First version"]}
    client = OnlinePaperClient(json_getter=lambda _: {"message": data})
    service = PaperRAGService(
        tmp_path, online_client=client, config_path=tmp_path / "config.yaml"
    )
    WorkspaceManager(tmp_path).initialize_workspace("study")
    assert service.import_online("study", "crossref", data["DOI"]).ok
    (source,) = (tmp_path / "paper-import-cache").glob("*.md")
    original = source.read_bytes()

    def fail(*_args):
        raise OSError("unable to save paper")

    monkeypatch.setattr(service.importer, "import_file", fail)
    data["title"] = ["Failed revision"]
    assert not service.import_online("study", "crossref", data["DOI"]).ok
    assert source.read_bytes() == original


def test_checkpoint_redacts_embedded_credentials_before_truncation(tmp_path):
    checkpoints = CheckpointManager(tmp_path)
    secret = "sk-examplefixture123456"
    original = {
        "task": "request with " + secret,
        "nested": [{"passwd": "example-pass"}],
    }
    path = checkpoints.save(
        "run",
        1,
        "failed",
        input_data=original,
        error="Authorization: Bearer example-authorization",
        result={"message": "x" * 492 + " " + secret},
    )
    raw = (path / "status.json").read_text(encoding="utf-8")
    assert "sk-exam" not in raw and "example-pass" not in raw
    assert "example-authorization" not in raw
    assert "[REDACTED]" in json.loads(raw)["input_summary"]["task"]
    assert original["task"].endswith(secret)


def test_tool_initialization_preserves_workspace_metadata(tmp_path):
    service = WorkspaceService(tmp_path)
    assert service.create("study", name="My study").ok
    path = Path(service.show("study").data["path"]) / "workspace.yaml"
    raw = yaml.safe_load(path.read_text(encoding="utf-8"))
    raw["extension"] = {"tag": "keep"}
    path.write_text(yaml.safe_dump(raw), encoding="utf-8")
    WorkspaceToolService(tmp_path).initialize_tools("study")
    assert service.show("study").data["name"] == "My study"
    assert yaml.safe_load(path.read_text(encoding="utf-8"))["extension"] == {
        "tag": "keep"
    }


def test_workspace_create_returns_only_the_persisted_display_name(tmp_path):
    service = WorkspaceService(tmp_path)
    assert service.create("study").ok
    assert service.create("study", name="unsaved").data == service.show("study").data


@pytest.mark.parametrize("bad_content", [b"id: [", b"\xff", None])
def test_bad_workspace_tool_does_not_hide_valid_siblings(tmp_path, bad_content):
    tools = WorkspaceToolService(tmp_path)
    tools.initialize_tools("study")
    for name in ("heatmap", "umap"):
        tools.add_builtin_tool("study", "python", name)
    path = tools.tool_path("study", "python", "umap") / "tool.yaml"
    if bad_content is None:
        data = yaml.safe_load(path.read_text(encoding="utf-8"))
        data["entrypoint"] = "README.md"
        path.write_text(yaml.safe_dump(data), encoding="utf-8")
    else:
        path.write_bytes(bad_content)
    assert [tool["id"] for tool in tools.list_tools("study")["python"]] == ["heatmap"]
    with pytest.raises(ToolManifestError):
        tools.load_manifest("study", "python", "umap")


def test_one_unreadable_workspace_does_not_hide_healthy_ones(tmp_path):
    service = WorkspaceService(tmp_path)
    assert service.create("healthy").ok
    assert service.create("broken").ok
    bad = tmp_path / "workspaces" / "broken" / "workspace.yaml"
    for text in ("id: [", "id: broken\nmetadata_version: []"):
        bad.write_text(text, encoding="utf-8")
        assert [entry["id"] for entry in service.list().data] == ["healthy"]
        assert service.show("broken").error.code == "workspace_error"
        assert bad.read_text(encoding="utf-8") == text


@pytest.mark.parametrize("plugin", ["harness", "rag"])
@pytest.mark.parametrize(
    "source",
    [
        '"""Entry accidentally omitted."""\n',
        "class Tool:\n    def execute(self): pass\n",
        "def execute(): pass\nexecute = None\n",
    ],
)
def test_required_plugin_without_execution_entry_cannot_report_healthy(
    tmp_path, plugin, source
):
    for name in ("harness", "rag"):
        shutil.copytree(Path("plugins") / name, tmp_path / "plugins" / name)
    (tmp_path / "plugins" / plugin / "main.py").write_text(source, encoding="utf-8")
    status = required_runtime_snapshot(tmp_path, resource_root=tmp_path)
    assert not status[plugin]["healthy"]
    assert status["diagnostics"][0]["code"] == "required_plugin_import_error"


def test_role_pipeline_passes_analysis_fields_and_does_not_store_credentials(kernel):
    result = kernel.execute_task(
        "Review report api_key=sk-examplefixture123456", use_agent_chain=True
    )
    assert result["status"] == "success"
    analysis = result["metadata"]["alpha_result"]
    generated = result["metadata"]["gamma_result"]
    assert generated["metadata"]["complexity"] == analysis["complexity"]
    assert analysis["recommendations"][0] in generated["content"]
    for name in ("alpha", "beta", "gamma", "delta"):
        assert "sk-examplefixture123456" not in str(kernel.load_agent_state(name))


def test_non_boolean_override_cannot_enable_collaboration(kernel):
    result = kernel.execute_task("Review report", use_agent_chain="false")
    assert result["metadata"]["agent_mode"] == "single"
    assert "chain" not in result["metadata"]
    assert result["metadata"]["harness"]["finalized"]


@pytest.mark.parametrize(
    "query, params, action, output_field",
    [
        (
            "Cox 生存回归",
            {
                "times": [1, 1, 2, 2],
                "events": [1, 1, 0, 0],
                "covariates": [[0, 1, 0, 1]],
            },
            "cox",
            "hazard_ratios",
        ),
        (
            "Log-rank 检验",
            {"times1": [1], "events1": [1], "times2": [2], "events2": [1]},
            "logrank",
            "p_value",
        ),
    ],
)
def test_structured_survival_task_reaches_the_requested_calculation(
    kernel, query, params, action, output_field
):
    result = kernel.execute_task(query, params=params)
    assert result["status"] == "success", result
    assert result["action"] == "r.survival." + action
    assert output_field in result["output"]
    assert result["metadata"]["harness"]["finalized"]


def test_survival_inference_preserves_intent_and_requires_complete_parameters():
    one = {"times": [1], "events": [1]}
    cox = {**one, "covariates": [[0]]}
    paired = {"times1": [1], "events1": [1], "times2": [2], "events2": [1]}
    for query in ("生存分析", "Cox 回归", "proportional hazards"):
        assert select_plugin_action(query, cox) == ("r-survival", "r.survival.cox")
    for query in ("生存分析", "对数秩检验", "logrank", "log rank test"):
        assert select_plugin_action(query, paired) == (
            "r-survival",
            "r.survival.logrank",
        )
    assert select_plugin_action("Kaplan-Meier 生存估计", cox)[1] == "r.survival.km"
    for query in (
        "Cox 生存回归",
        "比较两组生存曲线的 log-rank 检验",
        "Cox or Kaplan-Meier",
    ):
        assert select_plugin_action(query, one) == (None, None)
    assert select_plugin_action("解释 Cox 回归", {}) == (None, None)
    assert select_plugin_action("Cox regression", {"x": [1], "y": [2]}) == (None, None)


def test_scoped_generation_plugin_stops_when_workspace_has_no_evidence(
    kernel, tmp_path
):
    workspace = WorkspaceManager(tmp_path).initialize_workspace("study")
    result = kernel.execute_task(
        "Use only workspace evidence about quasar",
        plugin_name="medical-writing",
        action="standard.consort",
        params={
            "text": "User supplied content",
            "_workspace": {"path": str(workspace.path), "id": workspace.id},
        },
    )
    assert result["action"] == "rag.insufficient_evidence"
    assert result["metadata"]["permission"] == {"checked": True, "result": "allowed"}
    assert result["metadata"]["evidence_gate"]["generation_skipped"]
    assert result["metadata"]["harness"]["finalized"]


def test_responses_limit_is_canonical_after_save_reload_and_edit(tmp_path):
    config = tmp_path / "config.yaml"
    manager = LLMConfigManager(ConfigCenter(config))
    settings = dict(
        base_url="https://example.test/v1",
        api_format="responses",
        model="demo",
        api_key="fixture",
        max_output_tokens=72,
    )
    assert manager.add_provider("demo", settings, set_current=True)["ok"]
    manager = LLMConfigManager(ConfigCenter(config))
    assert manager.create_client().config.generation["max_tokens"] == 72
    assert manager.add_provider("demo", {"max_output_tokens": 80})["ok"]
    assert manager.create_client().config.generation["max_tokens"] == 80
    assert not manager.add_provider("demo", {"max_output_tokens": 2, "max_tokens": 3})[
        "ok"
    ]
    assert manager.create_client().config.generation["max_tokens"] == 80


@pytest.mark.parametrize("api", ["openai", "anthropic"])
def test_partial_provider_answer_never_persisted_as_a_completed_run(
    kernel, monkeypatch, api
):
    settings = dict(
        base_url="https://example.test/v1",
        api_format=api,
        model="demo",
        api_key="fixture",
    )
    assert kernel.llm_manager.add_provider("demo", settings, set_current=True)["ok"]
    frames = (
        [
            {"choices": [{"delta": {"content": "partial"}}]},
            {"choices": [{"finish_reason": "error"}]},
        ]
        if api == "openai"
        else [
            {"type": "content_block_delta", "delta": {"text": "partial"}},
            {
                "type": "message_delta",
                "delta": {"stop_reason": "model_context_window_exceeded"},
            },
            {"type": "message_stop"},
        ]
    )
    monkeypatch.setattr(
        ConfiguredLLMClient, "_post_json_stream", lambda *a, **kw: iter(frames)
    )
    result = kernel.execute_task("Review report")
    assert result["status"] == "llm_error" and result["output"] is None
    assert result["error"]["code"] == "incomplete_response"
    assert result["metadata"]["harness"]["finalized"]
    assert kernel.checkpoint_manager.load_latest(result["run_id"])["state"] == "failed"
