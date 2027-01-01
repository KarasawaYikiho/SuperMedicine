"""Numerical reference cases and boundary checks for research plugins."""

from __future__ import annotations

import math
from contextlib import nullcontext
from types import SimpleNamespace

import pytest

from plugins.tools.r_survival import cox_ph, kaplan_meier, logrank_test
from plugins.tools.r_survival import main as survival


def test_python_stats_rejects_extra_groups_and_boolean_measurements():
    from plugins.tools.python_stats.main import execute

    groups = {"group1": [1, 2], "group2": [2, 4], "group3": [3, 6]}
    assert execute("stats.ttest", groups)["status"] == "plugin_error"
    assert execute("stats.anova", {"groups": [[1, 2]]})["status"] == "plugin_error"
    assert execute("stats.descriptive", {"data": [1, True]})["status"] == "plugin_error"


def test_km_censors_leave_once_and_ties_remain_at_risk():
    fit = kaplan_meier([1, 2, 2, 3, 4], [0, 0, 1, 1, 1])
    assert [p.at_risk for p in fit.time_points] == [4, 2, 1]
    assert [p.censored for p in fit.time_points] == [1, 0, 0]
    assert [p.survival_prob for p in fit.time_points] == [0.75, 0.375, 0]
    assert fit.median_survival == 3


def test_km_uses_unrounded_probability_to_find_the_median():
    fit = kaplan_meier([1] * 5000 + [2] * 5001, [1] * 5000 + [0] * 5001)
    assert fit.median_survival is None


def test_logrank_uses_exact_chi_square_tail_and_preserves_small_probabilities():
    fit = logrank_test([1], [1], [2], [1])
    assert fit.statistic == 1
    assert fit.p_value == pytest.approx(0.31731050786291415)
    separated = logrank_test(list(range(30)), [1] * 30, list(range(30, 60)), [1] * 30)
    assert 0 < separated.p_value < 1e-8


def test_cox_breslow_ties_and_correlated_predictors_match_reference():
    # Independent statsmodels PHReg fit with ties="breslow".
    fit = cox_ph(
        [1, 1, 2, 3, 3, 5, 6, 7, 8, 9],
        [1, 1, 0, 1, 1, 1, 0, 1, 0, 1],
        [[1, 4, 2, 3, 5, 2, 1, 0, 6, 3], [0, 1, 0, 1, 1, 0, 1, 1, 0, 0]],
    )
    assert fit.converged
    assert fit.coefficients == pytest.approx([0.02853518, 0.855696])
    assert fit.standard_errors == pytest.approx([0.2252429, 0.9867823])
    assert fit.p_values == pytest.approx([0.89918873, 0.38585554])
    assert fit.log_likelihood == pytest.approx(-10.756048984340884)


def test_balanced_tied_cox_partial_likelihood_is_log_probability():
    fit = cox_ph([1, 1, 2, 2], [1, 1, 0, 0], [[0, 1, 0, 1]])
    assert fit.hazard_ratios == [1]
    assert fit.log_likelihood == pytest.approx(-2 * math.log(4))


@pytest.mark.parametrize(("action", "params"), [
    ("km", {"times": [-1], "events": [1]}),
    ("logrank", {"times1": [1], "events1": [0], "times2": [2], "events2": [0]}),
    ("logrank", {"times1": [1], "events1": [1], "times2": [2], "events2": [1],
                 "times3": [3], "events3": [1]}),
    ("cox", {"times": [1, 2, 3], "events": [0, 0, 0], "covariates": [[1, 2, 3]]}),
    ("cox", {"times": [1, 2, 3], "events": [1, 0, 1], "covariates": [[1, 1, 1]]}),
    ("cox", {"times": [1, 2, 3], "events": [1, 0, 1], "covariates": [[0, 1, 1]]}),
])
def test_survival_does_not_report_an_unidentified_fit_as_success(action, params):
    result = survival.execute(f"r.survival.{action}", params)
    assert result["status"] == "plugin_error"
    assert result["output"] is None


@pytest.mark.parametrize(("action", "params"), [
    ("km", {"times": [1, 2], "events": [1]}),
    ("logrank", {"times1": [1], "events1": [1], "times2": [], "events2": []}),
    ("cox", {"times": [1, 2], "events": [1, 0], "covariates": [[1, math.inf]]}),
])
def test_r_backend_rejects_malformed_samples_before_dispatch(monkeypatch, action, params):
    monkeypatch.setattr(survival, "_r_backend_status", lambda: {"available": True})
    monkeypatch.setattr(survival, f"{action}_tool_r", lambda *args: pytest.fail("dispatched"))
    result = survival.execute(f"r.survival.{action}", {"backend": "r", **params})
    assert result["status"] == "plugin_error"


def test_r_median_is_read_from_the_summary_and_missing_intervals_are_nullable(monkeypatch):
    table = SimpleNamespace(names=["median"], rx2=lambda name: [4.0])
    data = {"time": [4.0], "surv": [0.5], "table": table}
    summary = SimpleNamespace(names=list(data), rx2=data.__getitem__)

    class R:
        def __call__(self, code):
            return lambda times, events: object()

        def __getitem__(self, key):
            assert key == "summary"
            return lambda fit: summary

    runtime = SimpleNamespace(
        r=R(), FloatVector=list, IntVector=list, default_converter=SimpleNamespace(context=nullcontext)
    )
    monkeypatch.setattr(survival, "_r_backend_imports", lambda: (runtime, lambda name: None))
    fit = survival.km_tool_r([4, 5], [1, 0])
    assert fit["median_survival"] == 4
    assert fit["time_points"][0]["confidence_lower"] is None


def test_rag_null_entry_is_distinct_from_missing_context(tmp_path):
    from plugins.rag.main import execute

    options = {"key": "trial", "storage_dir": str(tmp_path)}
    assert not execute("rag.context.retrieve", options)["output"]["found"]
    assert execute("rag.context.store", {**options, "data": None})["status"] == "success"
    result = execute("rag.context.retrieve", options)["output"]
    assert result["found"] is True and result["data"] is None


def test_rag_never_attaches_two_excerpts_to_the_same_chunk(tmp_path):
    from plugins.rag.providers import LocalRAGProvider

    provider = LocalRAGProvider(tmp_path)
    first = {"document_id": "a", "chunk_id": "a:1"}
    provider.add_document("first evidence", first)
    provider.add_document("second evidence", {"document_id": "a"})
    with pytest.raises(ValueError, match="Conflicting"):
        provider.add_documents([("third evidence", {}), ("changed evidence", first)])
    with pytest.raises(ValueError, match="duplicate"):
        provider.replace_document("a", [("other", first), ("different", first)])
    items = provider.query("evidence")["items"]
    assert {item["chunk_id"] for item in items} == {"a:1", "a:2"}
    assert {item["snippet"] for item in items} == {"first evidence", "second evidence"}


def test_pubmed_scores_follow_esearch_and_never_use_a_referenced_papers_doi(monkeypatch):
    from plugins.rag.pubmed_provider import PubmedRAGProvider

    engine = SimpleNamespace(check=lambda *a, **kw: SimpleNamespace(value="allowed"))
    provider = PubmedRAGProvider(permission_engine=engine, agent_id="reader")
    ids = {"esearchresult": {"idlist": ["123", "456"]}}
    article = """<PubmedArticle><MedlineCitation>
        <PMID>{}</PMID><Article><ArticleTitle>Data</ArticleTitle></Article>
        </MedlineCitation><PubmedData><ReferenceList><Reference><ArticleIdList>
        <ArticleId IdType="doi">10.0000/unrelated</ArticleId>
        </ArticleIdList></Reference></ReferenceList></PubmedData></PubmedArticle>"""

    def query(*pmids):
        articles = "".join(article.format(pmid) for pmid in pmids)
        xml = f"<PubmedArticleSet>{articles}</PubmedArticleSet>"
        monkeypatch.setattr(provider, "_get", lambda url, parse_json: ids if parse_json else xml)
        return provider.query("trial")

    result = query("456", "123")
    assert [(i["pmid"], i["score"], i["doi"]) for i in result["items"]] == [
        ("123", 1.0, ""), ("456", 0.95, ""),
    ]
    for pmids in [(), ("123",), ("123", "123"), ("123", "999")]:
        failed = query(*pmids)
        assert failed["status"] == "error" and not failed["items"]


@pytest.mark.parametrize("field,value", [
    ("year", 2025.9), ("year", math.inf), ("year", 0),
    ("confidence", True), ("confidence", math.nan), ("confidence", 1.1),
    ("title", "  "), ("journal", "  "),
])
def test_citations_reject_invalid_provenance_and_fields(field, value):
    from plugins.standards.medical_citation.main import execute

    source = {"authors": ["Alex Doe"], "title": "Study", "journal": "J",
              "year": "2025", "volume": "3", field: value}
    result = execute("standard.citation.ama", {"sources": {"s": source}, "source_id": "s"})
    assert result["status"] == "plugin_error"
    assert result["output"] is None


def test_reporting_headings_do_not_satisfy_items_or_hide_an_uncited_fact():
    from plugins.standards.medical_writing.main import execute

    text = "方法。Mortality was 3.2%. This may need review."
    output = execute("standard.consort", {"text": text})["output"]
    assert output["found_items"] == 0
    assert output["claim_audit_summary"]["blocked_claims"] == 1
    assert output["citation_errors"][0]["claim"] == "Mortality was 3.2%"
    result = execute("standard.prisma", {"text": "The authors reported their work."})
    assert not next(i for i in result["output"]["details"] if i["item_id"] == 11)["found"]


def test_monitor_normalizes_denials_and_reports_physical_line_numbers(tmp_path):
    from plugins.harness.monitor import AgentMonitor, AgentPerformanceMonitor

    audit = tmp_path / "audit.jsonl"
    audit.write_text('{"result":"denied"}\n{"result":"DENIED"}\n{"result":"allowed"}\n', encoding="utf-8")
    assert len(AgentMonitor(audit).get_denied_actions()) == 2
    perf = tmp_path / "perf.jsonl"
    perf.write_text(
        '\nnot json\n{"agent_id":"a","success":true,"duration_ms":-1,"retries":0}\n'
        '{"agent_id":"a","success":true,"duration_ms":3,"retries":false}\n', encoding="utf-8",
    )
    monitor = AgentPerformanceMonitor(perf)
    assert monitor.get_stats() == {}
    assert [(w["line"], w["code"]) for w in monitor.warnings] == [
        (2, "malformed_json"), (3, "invalid_duration"), (4, "invalid_retries"),
    ]


def test_figure_workflow_uses_real_references_and_rejects_failed_qa(tmp_path, monkeypatch):
    mpl = pytest.importorskip("matplotlib")
    pytest.importorskip("pandas")
    from matplotlib.figure import Figure
    from matplotlib.backends.backend_agg import FigureCanvasAgg
    from plugins.figure import runner

    with mpl.rc_context():
        data = tmp_path / "table.csv"
        data.write_text("sample,value\na,0.2\nb,0.8\n", encoding="utf-8")
        params = {"task": "profile", "data_path": str(data), "use_sciplots": False}
        result = runner.execute("figure.workflow", params)
        assert result["status"] == "success"
        steps = result["output"]["steps"]
        assert steps["step_2_chart_select"]["full_reference"].startswith("# ")
        assert steps["step_5_plot_recipe"]["recipes"].startswith("# ")
        params["data_path"] = str(tmp_path / "missing.csv")
        assert runner.execute("figure.workflow", params)["status"] == "plugin_error"
        fig = Figure()
        FigureCanvasAgg(fig)
        ax = fig.subplots()
        try:
            def audit(figure):
                assert [text.get_text() for text in ax.texts] == ["a"]
                return [("FAIL", "missing glyph")]

            monkeypatch.setattr(runner.qa_mod, "audit_layout", audit)
            result = runner.execute("figure.workflow", {
                "fig": fig, "task": "export", "basename": str(tmp_path / "plot"),
                "formats": ["png"], "use_sciplots": False,
            })
            assert result["status"] == "plugin_error"
            assert result["output"]["steps"]["step_7_export"]["status"] == "skipped"
            assert not (tmp_path / "plot.png").exists()
        finally:
            fig.clear()


def test_figure_profile_has_json_safe_missing_statistics():
    import json

    pytest.importorskip("matplotlib")
    pd = pytest.importorskip("pandas")
    from plugins.figure.profile import profile_data, render_report

    data = pd.DataFrame({"empty": [None, None], "signal": [0.1, 0.5]})
    result = profile_data(data)
    assert result["columns"]["empty"]["type"] == "unknown"
    assert result["columns"]["signal"]["skewness"] is None
    assert "unknown" in render_report(result)
    json.dumps(result, allow_nan=False)


def test_grayscale_preview_does_not_replace_a_color_png(tmp_path):
    pytest.importorskip("matplotlib")
    image = pytest.importorskip("PIL.Image")
    from matplotlib.figure import Figure
    from matplotlib.backends.backend_agg import FigureCanvasAgg
    from plugins.figure.audit import check_figure
    from plugins.figure.export import export_figure

    fig = Figure()
    FigureCanvasAgg(fig)
    fig.subplots()
    color = tmp_path / "plot.png"
    color.write_bytes(b"existing file")
    try:
        with pytest.raises(ValueError):
            export_figure(fig, str(tmp_path / "plot"), formats="jpeg")
        paths = export_figure(fig, str(tmp_path / "plot"), formats="svg", grayscale_preview=True, dpi=72)
        assert color.read_bytes() == b"existing file"
        assert len(paths) == 2 and paths[1].endswith("_grayscale.png")
    finally:
        fig.clear()
    anisotropic = tmp_path / "anisotropic.png"
    image.new("RGB", (300, 150)).save(anisotropic, dpi=(300, 150))
    issues, _ = check_figure(str(anisotropic), min_dpi=300, target_inches=(1, 1))
    assert [severity for severity, _ in issues] == ["FAIL"]


@pytest.mark.parametrize(("tool", "dependency"), [("umap", "umap"), ("heatmap", "seaborn")])
@pytest.mark.parametrize("broken", ["import", "api"])
def test_visual_tool_check_rejects_installed_but_unusable_packages(
    monkeypatch, capsys, tool, dependency, broken,
):
    import importlib
    import json
    import sys

    runner = importlib.import_module(f"plugins.tools.{tool}.runner")
    monkeypatch.setattr(sys, "argv", ["runner.py", "--check-deps"])
    monkeypatch.setattr(runner, "missing", lambda packages: [])

    def load(package):
        if package == dependency and broken == "import":
            raise ImportError("private installation details")
        return SimpleNamespace()

    # Isolate the runner instead of altering imports for the entire test process.
    monkeypatch.setattr(runner, "importlib", SimpleNamespace(import_module=load))
    assert runner.main() == 2
    response = json.loads(capsys.readouterr().out)
    assert response["status"] == "error" and response["package"] == dependency
    assert "private" not in response["error"]
