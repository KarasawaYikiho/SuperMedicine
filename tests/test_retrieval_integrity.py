"""Regression coverage for retrieval, source identity and durable paper imports."""

from __future__ import annotations

import errno
import json
import multiprocessing
import shutil
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor
from pathlib import Path
from unittest.mock import Mock

import pytest

from core.kernel import Kernel
from core.kernel.citations import review_citations
from core.kernel.plugins import select_plugin_action
from core.llm_client import LLMClient
from core.paper_import import PaperImporter
from core.paper_import.contracts import PaperMetadataError
from core.services.rag import RAGService
from core.services.research import PaperRAGService
from core.workspace import WorkspaceManager
from permission.engine import PermissionEngine
from plugins.rag import main as rag_plugin
from plugins.rag.providers import LocalRAGProvider


def _write_document(index: Path, number: int) -> None:
    LocalRAGProvider(index).replace_document(
        str(number), [(f"corpus fixture {number}", {"page": 1})]
    )


def test_independent_writers_read_latest_snapshot_and_do_not_resurrect_removals(tmp_path):
    a = LocalRAGProvider(tmp_path)
    b = LocalRAGProvider(tmp_path)
    a.add_document("common text", {"document_id": "a"})
    b.add_document("common text", {"document_id": "b"})
    assert {s["document_id"] for s in a.query("common")["items"]} == {"a", "b"}
    assert b.remove_document("a") == 1
    a.replace_document("c", [("common text", {})])
    items = b.query("common")["items"]
    assert {s["document_id"] for s in items} == {"b", "c"}
    assert len({s["id"] for s in items}) == 2


def test_concurrent_reader_and_thread_or_process_writers_preserve_all_documents(tmp_path):
    reader = LocalRAGProvider(tmp_path)
    with ProcessPoolExecutor(
        max_workers=2, mp_context=multiprocessing.get_context("spawn")
    ) as processes, ThreadPoolExecutor(max_workers=4) as threads:
        writes = [
            (processes if i % 2 else threads).submit(_write_document, tmp_path, i)
            for i in range(24)
        ]
        for job in writes:
            job.result(timeout=60)
            reader.query("corpus")
    assert {s["document_id"] for s in reader.query("corpus", 30)["items"]} == {
        str(i) for i in range(24)
    }


def test_atomic_write_failure_keeps_last_committed_snapshot_and_no_temporary_file(tmp_path):
    provider = LocalRAGProvider(tmp_path)
    provider.add_document("stable evidence", {"id": "old"})
    before = set(tmp_path.iterdir())
    with pytest.raises(TypeError):
        provider.replace_document("old", [("broken", {"bad": object()})])
    assert set(tmp_path.iterdir()) == before
    assert provider.query("stable")["items"][0]["id"] == "old"
    assert provider.query("broken")["items"] == []


@pytest.mark.parametrize("invalid", ["{}", "[null]", '[{"text": "bad", "tokens": [3]}]'])
def test_wrong_shape_index_is_not_overwritten(tmp_path, invalid):
    provider = LocalRAGProvider(tmp_path)
    index = tmp_path / "documents.json"
    index.write_text(invalid, encoding="utf-8")
    with pytest.raises(ValueError):
        provider.add_document("new fixture")
    assert index.read_text(encoding="utf-8") == invalid


def test_bad_paper_metadata_cannot_leave_an_orphan_copy(tmp_path):
    manager = WorkspaceManager(tmp_path)
    workspace = manager.initialize_workspace("research")
    source = tmp_path / "fixture.txt"
    source.write_text("example", encoding="utf-8")
    importer = PaperImporter(manager)
    with pytest.raises(PaperMetadataError):
        importer.import_file(workspace.id, source, {"tags": "not a list"})
    assert not list((workspace.path / "papers" / "originals").iterdir())
    assert importer.list_papers(workspace.id) == []


def test_search_snapshot_is_revalidated_and_parallel_queries_are_independent(tmp_path):
    import os

    provider = LocalRAGProvider(tmp_path)
    provider.add_documents([("blue " * 3, {"id": "a"}), ("pink " * 3, {"id": "b"})])
    index = tmp_path / "documents.json"
    original = index.stat()
    terms = ["blue", "pink"] * 20
    with ThreadPoolExecutor(max_workers=4) as pool:
        results = pool.map(lambda term: provider.query(term)["items"][0]["id"], terms)
        assert list(results) == ["a", "b"] * 20
    index.write_bytes(index.read_bytes().replace(b"blue", b"gold"))
    os.utime(index, ns=(original.st_atime_ns, original.st_mtime_ns))
    assert provider.query("blue")["items"] == []
    assert provider.query("gold")["items"][0]["id"] == "a"
    index.write_bytes(b"{}")
    with pytest.raises(ValueError, match="Malformed"):
        provider.query("gold")
    index.unlink()
    assert provider.query("gold")["items"] == []


def test_native_bm25_preserves_weights_stable_ties_and_legacy_terms(tmp_path):
    import math

    docs = [
        {"id": str(i), "text": text, "tokens": text.split()}
        for i, text in enumerate(["same. term", "same. term", "term term term", "other"])
    ]
    (tmp_path / "documents.json").write_text(json.dumps(docs), encoding="utf-8")
    provider = LocalRAGProvider(tmp_path)
    long_query = " ".join(f"unique{i}" for i in range(1200)) + " same same term"
    hits = provider.query(long_query, top_k=10**25)["items"]
    assert provider.query(long_query, top_k=10**25)["items"] == hits
    assert [hit["id"] for hit in hits] == ["0", "1", "2"]
    assert hits[0]["score"] == round(math.log(2) + math.log(1 + 1.5 / 3.5), 4)
    assert hits[2]["score"] == round(math.log(1 + 1.5 / 3.5) * 7.5 / (3 + 1.5 * 1.375), 4)


def test_search_does_not_expose_cached_documents(tmp_path):
    provider = LocalRAGProvider(tmp_path)
    provider.add_document("test document", {"labels": ["original"]})
    for _ in range(3):
        item = provider.query("document")["items"][0]
        assert item["metadata"]["labels"] == ["original"]
        item["metadata"]["labels"].clear()


def test_repeat_import_applies_changed_chunk_settings(tmp_path):
    config = tmp_path / "settings.yaml"
    config.write_text("rag: {chunk_size: 6, chunk_overlap: 2}", encoding="utf-8")
    manager = WorkspaceManager(tmp_path)
    workspace = manager.initialize_workspace("settings")
    importer = PaperImporter(manager, config_path=config)
    file = tmp_path / "note.txt"
    file.write_text("abcdefghijkl", encoding="utf-8")
    assert importer.import_file(workspace.id, file).status == "imported"
    config.write_text("rag: {chunk_size: 4, chunk_overlap: 0}", encoding="utf-8")
    assert importer.import_file(workspace.id, file).duplicate
    index = workspace.path / ".supermedicine/rag/local/documents.json"
    assert [item["text"] for item in json.loads(index.read_bytes())] == ["abcd", "efgh", "ijkl"]


def test_external_limits_fallback_and_local_only_are_enforced(tmp_path, monkeypatch):
    from core.config_center import ConfigCenter
    from core.runtime_capabilities import RuntimeInvariantError
    from plugins.rag.pubmed_provider import PubmedRAGProvider

    path = tmp_path / "config.yaml"
    config = ConfigCenter(path)
    config.set("rag", {"provider": "hybrid", "timeout_seconds": 7, "external_fallback": "error"})
    seen = []

    def fail(provider, query, top_k):
        seen.append(provider.connect()["metadata"]["resource"]["timeout_seconds"])
        return {"status": "error", "errors": [{"code": "unavailable"}]}

    monkeypatch.setattr(PubmedRAGProvider, "query", fail)
    rag = RAGService(config, path)
    assert rag.retrieve("q", local_only=True).status == "empty"
    with pytest.raises(RuntimeInvariantError) as exc:
        rag.retrieve("q")
    assert exc.value.code == "rag_external_unavailable"
    assert seen == [7]


def test_optional_hybrid_avoids_unusable_external_queries(tmp_path, monkeypatch):
    from core.config_center import ConfigCenter
    from core.runtime_capabilities import RuntimeInvariantError
    from plugins.rag.pubmed_provider import PubmedRAGProvider

    config = ConfigCenter(tmp_path / "config.yaml")
    rag = RAGService(config, tmp_path / "config.yaml")
    LocalRAGProvider(tmp_path / "rag/local").add_document("test text", {"id": "a"})
    query = Mock(return_value={"status": "error"})
    monkeypatch.setattr(PubmedRAGProvider, "query", query)
    for limit in [{"top_k": 1}, {"max_context_chars": 1}, {"max_context_chars": 0}]:
        config.set("rag", {"provider": "hybrid", **limit})
        result = rag.retrieve("test")
        assert result.status == ("empty" if limit.get("max_context_chars") == 0 else "used")
    query.assert_not_called()
    config.set("rag", {"top_k": 1, "provider": "hybrid", "external_fallback": "error"})
    with pytest.raises(RuntimeInvariantError) as error:
        rag.retrieve("test")
    assert error.value.code == "rag_external_unavailable"
    query.assert_called_once()


def test_explicit_minimum_filters_all_rag_views_before_returning(tmp_path):
    params = {"query": "sample", "storage_dir": str(tmp_path), "documents": ["sample one"]}
    out = rag_plugin.execute("rag.query", {**params, "min_score": 20})["output"]
    assert all(out[key] == [] for key in ("items", "results", "relevance_scores", "source_metadata"))
    for invalid in ("nan", -1, True):
        result = rag_plugin.execute("rag.query", {
            **params, "min_score": invalid, "documents": ["not inserted"],
        })
        assert result["status"] == "plugin_error"
    assert not LocalRAGProvider(tmp_path).query("inserted")["items"]


def test_reimport_repairs_failed_index_from_original_without_replacing_curated_metadata(
    tmp_path, monkeypatch
):
    manager = WorkspaceManager(tmp_path)
    workspace = manager.initialize_workspace("research")
    importer = PaperImporter(manager)
    original = tmp_path / "first.md"
    original.write_text("quasar benchmark", encoding="utf-8")
    metadata = {"title": "Curated", "doi": "10.1234/ABCD", "pmid": "321"}
    with monkeypatch.context() as patch:
        patch.setattr(RAGService, "index_workspace_document", Mock(side_effect=OSError))
        result = importer.import_file(workspace.id, original, metadata)
    failed = PaperRAGService.import_payload(result)
    assert failed["index_status"] == "imported_with_index_error"
    assert failed["warnings"] and result.metadata.stored_path.is_file()
    other = tmp_path / "other.md"
    other.write_text("different content", encoding="utf-8")
    repaired = importer.import_file(
        workspace.id, other, {"doi": "10.1234/abcd", "title": "Other title"}
    )
    assert repaired.duplicate and repaired.status == "imported"
    index = workspace.path / ".supermedicine" / "rag" / "local"
    reader = LocalRAGProvider(index)
    item = reader.query("quasar")["items"][0]
    assert item["title"] == "Curated"
    assert item["doi"] == metadata["doi"] and item["pmid"] == "321"
    assert reader.query("different")["items"] == []
    assert reader.remove_document(result.metadata.id) == 1
    reimported = importer.import_file(workspace.id, original)
    assert reimported.status == "imported" and reimported.duplicate
    assert len(reader.query("quasar")["items"]) == 1


def test_duplicate_imports_are_serialized_with_one_copy_and_one_index(tmp_path):
    manager = WorkspaceManager(tmp_path)
    workspace = manager.initialize_workspace("same")
    importer = PaperImporter(manager)
    paper = tmp_path / "article.md"
    paper.write_text("quasar benchmark", encoding="utf-8")
    with ThreadPoolExecutor(max_workers=4) as executor:
        results = list(executor.map(lambda _: importer.import_file(workspace.id, paper), range(8)))
    assert sum(not result.duplicate for result in results) == 1
    assert all(result.status == "imported" for result in results)
    assert len(list((workspace.path / "papers" / "originals").iterdir())) == 1
    reader = LocalRAGProvider(workspace.path / ".supermedicine" / "rag" / "local")
    assert len(reader.query("quasar")["items"]) == 1


def test_concurrent_first_use_never_writes_through_another_writer_lock(tmp_path):
    from threading import Barrier
    from time import sleep

    from core.secure_files import exclusive_writer

    barrier = Barrier(8)
    lock = tmp_path / "new.lock"
    active = []

    def enter(index):
        barrier.wait(timeout=10)
        with exclusive_writer(lock):
            active.append(index)
            sleep(0.003)
            assert active == [index]
            active.pop()

    with ThreadPoolExecutor(max_workers=8) as pool:
        list(pool.map(enter, range(8)))
    assert lock.read_bytes() == b""


def test_ocr_empty_and_non_indexed_text_are_not_reported_as_indexed(tmp_path):
    from pypdf import PdfWriter

    manager = WorkspaceManager(tmp_path)
    workspace = manager.initialize_workspace("empty")
    importer = PaperImporter(manager)
    blank = tmp_path / "blank.pdf"
    writer = PdfWriter()
    writer.add_blank_page(300, 300)
    writer.write(blank)
    for duplicate in (False, True):
        result = PaperRAGService.import_payload(importer.import_file(workspace.id, blank))
        assert result["index_status"] == "ocr_required"
        assert result["duplicate"] is duplicate
        assert result["warnings"]
    paper = tmp_path / "empty.txt"
    paper.write_text("  \n", encoding="utf-8")
    assert importer.import_file(workspace.id, paper).status == "imported_with_index_error"
    bib = tmp_path / "bibliography.bib"
    bib.write_text("citation fixture", encoding="utf-8")
    assert importer.import_file(workspace.id, bib).status == "not_indexed"


def test_import_honors_explicit_chunk_config_and_rejects_nonadvancing_stride(tmp_path):
    path = tmp_path / "external.yaml"
    path.write_text("rag: {chunk_size: 8, chunk_overlap: 2}", encoding="utf-8")
    workspace = WorkspaceManager(tmp_path).initialize_workspace("chunks")
    service = PaperRAGService(tmp_path, config_path=path)
    source = tmp_path / "sample.txt"
    source.write_text("abcdefghijklmnop", encoding="utf-8")
    assert service.import_paper("chunks", source).data["index_status"] == "imported"
    index = workspace.path / ".supermedicine/rag/local/documents.json"
    before = index.read_bytes()
    assert [item["text"] for item in json.loads(before)] == ["abcdefgh", "ghijklmn", "mnop"]
    path.write_text("rag: {chunk_size: 8, chunk_overlap: 8}", encoding="utf-8")
    source.write_text("new document", encoding="utf-8")
    failed = service.import_paper("chunks", source)
    assert failed.data["index_status"] == "imported_with_index_error"
    assert index.read_bytes() == before


def test_batch_seed_is_atomic_and_preserves_first_equal_score_hits(tmp_path, monkeypatch):
    from plugins.rag import providers

    writer = Mock(wraps=providers.atomic_json_write)
    monkeypatch.setattr(providers, "atomic_json_write", writer)
    provider = LocalRAGProvider(tmp_path)
    docs = [{"text": "quasar", "id": str(i)} for i in range(12)]
    with pytest.raises(ValueError):
        rag_plugin._seed_local_documents(provider, [*docs, None])
    assert not writer.called
    rag_plugin._seed_local_documents(provider, docs + docs)
    assert writer.call_count == 1
    assert [hit["id"] for hit in provider.query("quasar", 2)["items"]] == ["0", "1"]
    assert len(provider.query("quasar", 100)["items"]) == len(docs)


@pytest.mark.parametrize(("text", "code"), [
    ("rag: [", "config_unreadable"),
    ("agents: {max_retries: -1}", "agent_config_invalid"),
    ("agents: {mode: unknown}", "agent_config_invalid"),
])
def test_config_reload_failure_is_finalized_and_recoverable_after_repair(kernel, text, code):
    path = kernel.config.config_path
    original = path.read_bytes()
    path.write_text(text, encoding="utf-8")
    result = kernel.execute_task("quasar")
    assert result["error"]["code"] == code
    assert result["metadata"]["harness"]["finalized"]
    path.write_bytes(original)
    assert kernel.execute_task("Use only workspace evidence about quasar")["status"] == "success"


def test_invalid_ranking_and_agent_budget_stop_before_generation(kernel):
    kernel.config.set("rag", {"top_k": -1})
    kernel.config.save()
    result = kernel.execute_task("quasar")
    assert result["error"]["code"] == "rag_config_invalid"
    kernel.config.set("rag", {"top_k": 3})
    kernel.config.set("agents", {"max_steps": 3})
    kernel.config.save()
    result = kernel.execute_task("quasar", use_agent_chain=True)
    assert result["error"]["code"] == "agent_step_budget_exceeded"


@pytest.fixture
def kernel(tmp_path):
    config = tmp_path / "config.yaml"
    config.write_text("project: test\n", encoding="utf-8")
    policies = tmp_path / "policies"
    policies.mkdir()
    shutil.copyfile(
        PermissionEngine.default_policy_path(),
        policies / PermissionEngine.DEFAULT_POLICY_FILENAME,
    )
    return Kernel(config_path=config, policies_dir=policies)


@pytest.mark.parametrize(
    "query",
    [
        "检索 quasar 并总结，引用原文",
        "总结论文并引用来源",
        "What is the average damage in this medical image?",
        "Does Nature report a survival benefit?",
        "请解释统计回归和方差分析有什么区别",
        "AMA 和 Vancouver 引用格式差别是什么？",
        "Does a PRISMA checklist mention publication bias?",
    ],
)
def test_conversational_requests_do_not_trigger_tools(query):
    assert select_plugin_action(query, {"_workspace": {"id": "one"}}) == (None, None)


@pytest.mark.parametrize(
    ("query", "params", "action"),
    [
        ("请做描述性统计", {"data": [1, 2]}, "stats.descriptive"),
        ("t 检验", {"group1": [1, 2], "group2": [2, 3]}, "stats.ttest"),
        ("ANOVA", {"groups": [[1, 2], [2, 3]]}, "stats.anova"),
        ("生存分析", {"times": [1], "events": [0]}, "r.survival.km"),
        ("AMA", {"source_id": "x", "sources": {}}, "standard.citation.ama"),
        ("checklist", {"text": "report"}, "standard.consort"),
        ("检索论文", {"query": "quasar"}, "rag.query"),
        ("画图", {"data_path": "data.csv"}, "figure.workflow"),
    ],
)
def test_structured_tool_intents_are_preserved(query, params, action):
    assert select_plugin_action(query, params)[1] == action


def test_explicit_actions_use_same_selected_workspace_in_multi_mode(kernel, tmp_path):
    kernel.config.set_multi_agent_enabled(True)
    workspace = tmp_path / "workspaces" / "selected"
    index = workspace / ".supermedicine" / "rag" / "local"
    LocalRAGProvider(index).add_document("selected quasar", {"title": "Selected"})
    other = tmp_path / "rag" / "local"
    LocalRAGProvider(other).add_document("other quasar", {"title": "Other"})
    params = {
        "query": "quasar",
        "_workspace": {"path": str(workspace), "id": "selected"},
        "storage_dir": str(other),
    }
    for explicit in (False, True):
        kwargs = {"plugin_name": "rag-interface", "action": "rag.query"} if explicit else {}
        result = kernel.execute_task("检索论文", params=params, **kwargs)
        assert result["status"] == "success", result
        assert result["metadata"]["agent_mode"] == "single"
        assert result["metadata"]["rag"]["status"] == "used"
        assert result["metadata"]["harness"]["finalized"] is True
        assert result["metadata"]["sources"] == result["output"]["items"]
        assert [s["title"] for s in result["metadata"]["sources"]] == ["Selected"]
    assert params["storage_dir"] == str(other)
    direct = rag_plugin.execute("rag.query", params)
    assert [s["title"] for s in direct["output"]["items"]] == ["Selected"]


@pytest.mark.parametrize("multi", [False, True])
def test_chat_reuses_single_evidence_snapshot_and_flags_unknown_citations(
    kernel, tmp_path, monkeypatch, multi
):
    workspace = tmp_path / "workspaces" / "selected"
    index = workspace / ".supermedicine" / "rag" / "local"
    LocalRAGProvider(index).add_document("quasar benchmark", {"pmid": "101"})
    captured = {}

    class Client(LLMClient):
        def chat(self, messages, **kwargs):
            captured.update(json.loads(messages[4]["content"].split("\n", 1)[1]))
            return {"content": "Example [1] PMID:101; unsupported [8] PMID:202"}

        def complete(self, prompt, **kwargs):
            raise AssertionError("chat expected")

    monkeypatch.setattr(kernel.config, "get_llm_runtime_provider_name", lambda: "test")
    monkeypatch.setattr(kernel.llm_manager, "create_client", lambda: Client())
    retrieve = Mock(wraps=kernel._rag_service.retrieve)
    monkeypatch.setattr(kernel._rag_service, "retrieve", retrieve)
    result = kernel.execute_task(
        "检索 quasar 并引用原文",
        params={"_workspace": {"path": str(workspace), "id": "selected"}},
        use_agent_chain=multi,
    )
    assert result["status"] == "success", result
    assert retrieve.call_count == 1
    assert result["metadata"]["sources"] == captured["sources"]
    review = result["metadata"]["citation_review"]
    assert review["status"] == "unknown_reference"
    assert review["unknown_count"] == 2
    assert review["claim_support_checked"] is False
    if multi:
        assert result["metadata"]["role_review"]["scope"] == "plan"
        assert not result["metadata"]["role_review"]["answer_reviewed"]


def test_matching_identifiers_never_mark_a_claim_as_verified():
    result = review_citations(
        "cite", "Example [1] DOI: 10.1234/abc.", {"sources": [{"doi": "10.1234/ABC"}]}
    )
    assert result["status"] == "unverified" and result["unknown_count"] == 0
    assert not result["claim_support_checked"]
    assert review_citations("cite", "Example [1]", {"sources": []})["status"] == "unknown_reference"
    assert review_citations("hello", "Hello", {}) is None


@pytest.mark.parametrize("multi", [False, True])
@pytest.mark.parametrize(
    "question",
    [
        "仅依据当前工作区证据，是否有 quasar？",
        "只参考本地文献，总结 quasar。",
        "Use only workspace evidence about quasar",
        "Based solely on evidence from the current workspace, summarize quasar",
    ],
)
def test_explicit_local_only_gate_skips_external_and_generation(
    kernel, tmp_path, monkeypatch, multi, question
):
    from plugins.rag.pubmed_provider import PubmedRAGProvider

    kernel.config.set("rag", {"provider": "hybrid"})
    kernel.config.save()
    LocalRAGProvider(tmp_path / "rag" / "local").add_document("quasar")
    workspace = tmp_path / "workspaces" / "empty"
    workspace.mkdir(parents=True)
    external = Mock(side_effect=AssertionError("external search not permitted"))
    generation = Mock(side_effect=AssertionError("no answer without evidence"))
    monkeypatch.setattr(PubmedRAGProvider, "query", external)
    monkeypatch.setattr(kernel.llm_manager, "create_client", generation)
    monkeypatch.setattr(kernel, "_execute_agent_chain", generation)
    result = kernel.execute_task(
        question, params={"_workspace": {"path": str(workspace)}}, use_agent_chain=multi
    )
    assert result["status"] == "success", result
    assert result["action"] == "rag.insufficient_evidence"
    assert result["metadata"]["sources"] == []
    assert result["metadata"]["evidence_gate"]["generation_skipped"]
    assert result["metadata"]["harness"]["finalized"]
    external.assert_not_called()
    generation.assert_not_called()


def test_workspace_only_without_selection_never_uses_global_corpus(kernel, tmp_path):
    LocalRAGProvider(tmp_path / "rag" / "local").add_document("quasar")
    result = kernel.execute_task("仅根据工作区证据，回答 quasar 问题")
    assert result["action"] == "rag.insufficient_evidence"
    assert result["metadata"]["sources"] == []


def test_metadata_edits_refresh_all_chunks_and_avoid_stale_overwrites(tmp_path):
    from core.paper_import.contracts import PaperMetadataError

    manager = WorkspaceManager(tmp_path)
    workspace = manager.initialize_workspace("edits")
    importer = PaperImporter(manager)
    paper = tmp_path / "paper.md"
    paper.write_text("quasar benchmark " * 200, encoding="utf-8")
    original = importer.import_file(workspace.id, paper).metadata
    reader = LocalRAGProvider(workspace.path / ".supermedicine" / "rag" / "local")
    initial = reader.query("quasar")["items"]
    assert len(initial) > 1
    importer.update_paper_metadata(
        workspace.id, original.id, {"title": "New title", "doi": "10.1234/test", "pmid": "123"}
    )
    updated = reader.query("quasar")["items"]
    for before, after in zip(initial, updated, strict=True):
        assert before["created_at"] == after["created_at"]
        assert before["chunk_id"] == after["chunk_id"]
        assert after["title"] == "New title" and after["doi"] == "10.1234/test"
        assert after["pmid"] == "123"
    with pytest.raises(PaperMetadataError):
        importer.save_paper_metadata(workspace.id, original)
    assert importer.get_paper(workspace.id, original.id).title == "New title"


def test_negation_and_conversation_do_not_activate_local_only_gate():
    from core.kernel.citations import local_evidence_scope

    for question in ("不要只依据工作区证据", "检索工作区文献", "Do not use only workspace evidence"):
        assert local_evidence_scope(question) is None


def test_explicit_workspace_does_not_mix_in_previous_tool_context(kernel, tmp_path, monkeypatch):
    kernel.config.set("runtime_state", {
        "last_workspace_id": "old",
        "last_tool_import": {"workspace_id": "old", "tools": [{"id": "prior-tool-123"}]},
    })
    kernel.config.save()
    selected = WorkspaceManager(tmp_path).initialize_workspace("current")
    messages_seen = []

    class Client(LLMClient):
        def chat(self, messages, **kwargs):
            messages_seen.extend(messages)
            return {"content": "ok"}

        def complete(self, prompt, **kwargs):
            raise AssertionError("chat expected")

    monkeypatch.setattr(kernel.llm_manager, "create_client", lambda: Client())
    result = kernel.execute_task(
        "hello", params={"_workspace": {"id": selected.id, "path": str(selected.path)}}
    )
    assert result["status"] == "success", result
    assert "prior-tool-123" not in str(messages_seen)
    assert '"workspace_id": "current"' in messages_seen[3]["content"]
    messages_seen.clear()
    mismatch = kernel.execute_task(
        "hello", params={"_workspace": {"id": "old", "path": str(selected.path)}}
    )
    assert mismatch["status"] == "failed"
    assert mismatch["metadata"]["harness"]["finalized"]
    assert not messages_seen


@pytest.mark.parametrize("winerror", [None, 5, 32, 33])
def test_index_reader_retries_windows_replace_overlap(tmp_path, monkeypatch, winerror):
    from permission import state_files as secure_files

    provider = LocalRAGProvider(tmp_path)
    provider.add_document("first document")
    index = tmp_path / "documents.json"
    real_open = Path.open
    attempts = []

    def racing_open(path, *args, **kwargs):
        if path == index:
            attempts.append(path)
            if len(attempts) <= 2:
                # Windows io.open can expose only CRT EACCES, without winerror.
                error = PermissionError(errno.EACCES, "Permission denied", str(path))
                if winerror is not None:
                    error.winerror = winerror
                raise error
        return real_open(path, *args, **kwargs)

    monkeypatch.setattr(secure_files, "IS_POSIX", False)
    monkeypatch.setattr(Path, "open", racing_open)
    monkeypatch.setattr(secure_files.time, "sleep", lambda seconds: None)
    LocalRAGProvider(tmp_path)
    assert len(attempts) == 3
    assert [item["snippet"] for item in provider.query("document")["items"]] == ["first document"]


@pytest.mark.parametrize(("posix", "code", "attempts"), [(False, None, 13), (True, None, 1), (False, 123, 1)])
def test_unreadable_index_never_becomes_empty_or_overwritten(tmp_path, monkeypatch, posix, code, attempts):
    from permission import state_files as secure_files

    provider = LocalRAGProvider(tmp_path)
    provider.add_document("preserved")
    index = tmp_path / "documents.json"
    original = index.read_bytes()
    denied = PermissionError(errno.EACCES, "Permission denied", str(index))
    if code is not None:
        denied.winerror = code
    real_open = Path.open
    reads = []

    def fail_index_open(path, *args, **kwargs):
        if path == index:
            reads.append(path)
            raise denied
        return real_open(path, *args, **kwargs)

    with monkeypatch.context() as patch:
        patch.setattr(secure_files, "IS_POSIX", posix)
        patch.setattr(Path, "open", fail_index_open)
        patch.setattr(secure_files.time, "sleep", lambda seconds: None)
        with pytest.raises(PermissionError):
            provider.add_document("never committed")
    assert len(reads) == attempts
    assert index.read_bytes() == original


@pytest.mark.parametrize("code", [5, 32, 33])
def test_windows_replace_retries_brief_reader_contention(tmp_path, monkeypatch, code):
    import time

    provider = LocalRAGProvider(tmp_path)
    provider.add_document("first document")
    real_replace = Path.replace
    attempts = []

    def busy(path, destination):
        attempts.append(path)
        if len(attempts) <= 2:
            error = PermissionError("temporary Windows sharing conflict")
            error.winerror = code
            raise error
        return real_replace(path, destination)

    monkeypatch.setattr(Path, "replace", busy)
    monkeypatch.setattr(time, "sleep", lambda seconds: None)
    provider.add_document("second document")
    assert len(attempts) == 3 and len(set(attempts)) == 1
    assert len(provider.query("document")["items"]) == 2


@pytest.mark.parametrize("code", [5, 123])
def test_replace_denial_is_bounded_and_preserves_previous_index(tmp_path, monkeypatch, code):
    import time

    provider = LocalRAGProvider(tmp_path)
    provider.add_document("first document")
    original = set(tmp_path.iterdir())
    error = PermissionError("permanent denial")
    error.winerror = code
    replace = Mock(side_effect=error)
    monkeypatch.setattr(Path, "replace", replace)
    monkeypatch.setattr(time, "sleep", lambda seconds: None)
    with pytest.raises(PermissionError):
        provider.add_document("second document")
    assert replace.call_count == (13 if code == 5 else 1)
    assert set(tmp_path.iterdir()) == original
    assert [item["snippet"] for item in provider.query("document")["items"]] == ["first document"]


@pytest.mark.parametrize("multi", [False, True])
@pytest.mark.parametrize(
    "query",
    ["Use only workspace evidence about quasar", "仅依据当前工作区证据，是否有 quasar？"],
)
def test_scope_instructions_do_not_qualify_unrelated_sources(
    kernel, tmp_path, monkeypatch, query, multi
):
    workspace = tmp_path / "workspaces" / "current"
    provider = LocalRAGProvider(workspace / ".supermedicine" / "rag" / "local")
    provider.add_document("The workspace contains evidence about lunar cycles. 工作区证据。")
    generation = Mock(side_effect=AssertionError("no answer without relevant evidence"))
    monkeypatch.setattr(kernel.llm_manager, "create_client", generation)
    result = kernel.execute_task(
        query, params={"_workspace": {"path": str(workspace)}}, use_agent_chain=multi
    )
    assert result["action"] == "rag.insufficient_evidence", result
    generation.assert_not_called()
    assert provider.query("cycles")["items"]


def test_hybrid_chat_checks_the_requesting_agent_not_the_service_default(
    kernel, monkeypatch
):
    from permission.policy import PermissionResult
    from plugins.rag.pubmed_provider import PubmedRAGProvider

    kernel.config.set("rag", {"provider": "hybrid"})
    kernel.config.save()
    check = Mock(return_value=PermissionResult.DENIED)
    external = Mock(side_effect=AssertionError("no network for a denied request"))
    monkeypatch.setattr(kernel.permission_engine, "check", check)
    monkeypatch.setattr(PubmedRAGProvider, "_search", external)
    monkeypatch.setattr(kernel.llm_manager, "create_client", lambda: {"error": "no client"})
    result = kernel.execute_task("review quasar", agent_id="reviewer")
    assert result["metadata"]["rag"]["status"] == "degraded"
    assert check.call_args.args[:2] == ("reviewer", "rag.external.query")
    external.assert_not_called()


def test_citation_identifiers_adjacent_to_chinese_are_still_checked():
    review = review_citations(
        "引用", "参考PMID:101与文献10.1234/ABC，另见PMID：998。",
        {"sources": [{"pmid": "PMID:101", "doi": "10.1234/abc"}]},
    )
    assert review["identifiers_checked"] == 3
    assert review["unknown_count"] == 1


def test_reimport_restores_missing_archive_and_partial_chunks_without_overwriting_edits(tmp_path):
    manager = WorkspaceManager(tmp_path)
    workspace = manager.initialize_workspace("repair")
    importer = PaperImporter(manager)
    paper = tmp_path / "paper.md"
    paper.write_text("quasar benchmark " * 200, encoding="utf-8")
    imported = importer.import_file(workspace.id, paper, {"doi": "10.1234/abc"})
    archived = imported.metadata.stored_path
    index = workspace.path / ".supermedicine" / "rag" / "local"
    index_path = index / "documents.json"
    records = json.loads(index_path.read_text(encoding="utf-8"))
    assert len(records) > 1
    index_path.write_text(json.dumps(records[:1]), encoding="utf-8")
    archived.unlink()
    repaired = importer.import_file(workspace.id, paper)
    assert repaired.duplicate and repaired.status == "imported"
    assert archived.read_bytes() == paper.read_bytes()
    assert len(LocalRAGProvider(index).query("quasar")["items"]) == len(records)
    archived.write_text("local edit", encoding="utf-8")
    failed = importer.import_file(workspace.id, paper)
    assert failed.status == "imported_with_index_error"
    assert archived.read_text(encoding="utf-8") == "local edit"
    assert LocalRAGProvider(index).query("quasar")["items"] == []
    archived.unlink()
    other = tmp_path / "other.md"
    other.write_text("different paper", encoding="utf-8")
    mismatch = importer.import_file(workspace.id, other, {"doi": "10.1234/abc"})
    assert mismatch.status == "imported_with_index_error"
    assert not archived.exists()
