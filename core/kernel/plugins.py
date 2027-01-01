"""Conservative tool inference for structured requests without explicit routing."""

from __future__ import annotations

import re
from typing import Any


# The task supplies the intent; parameter names distinguish a real operation
# from a question about one. Never infer statistics using smoke-test fixtures.
_ROUTES = (
    ("rag-interface", "rag.query", ("query",), r"rag|retrieval|检索"),
    ("medical-citation", "standard.citation.vancouver", ("sources", "source_id"), r"vancouver"),
    ("medical-citation", "standard.citation.ama", ("sources", "source_id"), r"ama|citation|引用"),
    ("harness-core", "harness.integration.checkpoint", ("checkpoint_dir", "task_id"),
     r"harness|checkpoint|monitor|检查点|监控"),
    ("python-stats", "stats.ttest", ("group1", "group2"), r"t[ -]?test|t\s*检验"),
    ("python-stats", "stats.anova", ("groups",), r"anova|方差"),
    ("python-stats", "stats.regression", ("x", "y"), r"regression|回归"),
    ("python-stats", "stats.descriptive", ("data",), r"stats|statistics|descriptive|统计"),
    ("medical-writing", "standard.strobe", ("text",), r"strobe|观察性"),
    ("medical-writing", "standard.prisma", ("text",), r"prisma|系统综述|meta分析|meta-analysis"),
    ("medical-writing", "standard.stard", ("text",), r"stard|诊断准确性"),
    ("medical-writing", "standard.consort", ("text",),
     r"consort|随机对照|medical writing|checklist|写作规范|检查清单"),
)

_SURVIVAL_INPUTS = {
    "km": ("times", "events"),
    "cox": ("times", "events", "covariates"),
    "logrank": ("times1", "events1", "times2", "events2"),
}
_SURVIVAL_METHODS = {
    "km": re.compile(r"(?<![a-z])(?:kaplan|k[ -]?m)(?![a-z])"),
    "cox": re.compile(r"(?<![a-z])(?:cox|proportional hazards?)(?![a-z])|比例风险"),
    "logrank": re.compile(r"(?<![a-z])log[ -]?rank(?![a-z])|对数秩"),
}


def _survival_method(task: str, supplied: dict[str, Any]) -> str | None:
    """Never silently substitute an unadjusted KM curve for a requested model."""
    explicit = [name for name, pattern in _SURVIVAL_METHODS.items() if pattern.search(task)]
    if len(explicit) > 1:
        return None
    if explicit:
        method = explicit[0]
    elif re.search(r"(?<![a-z])survival(?![a-z])|生存", task):
        if any(key in supplied for key in _SURVIVAL_INPUTS["logrank"]):
            if any(key in supplied for key in _SURVIVAL_INPUTS["cox"]):
                return None
            method = "logrank"
        else:
            method = "cox" if "covariates" in supplied else "km"
    else:
        return None
    return method if all(supplied.get(key) is not None for key in _SURVIVAL_INPUTS[method]) else None


_FIGURE = re.compile(
    r"画图|绘图|图表|可视化|柱状图|散点图|折线图|箱线图|热力图|直方图|论文图|科研图|期刊图|数据图|"
    r"期刊样式|中文字体|字体配置|导出图|pdf导出|矢量图|灰度预览|检查图|合规|dpi检查|字体嵌入|"
    r"子图标签|对齐|视觉自检|缺字|裁切|刻度重叠|"
    r"(?<![a-z])(?:figure|plot|chart|scatter|heatmap|histogram|nature|science|ieee|cjk|"
    r"style setup|panel label|a/b/c|visual qa)(?![a-z])"
)


def select_plugin_action(
    task: str, params: dict[str, Any] | None = None
) -> tuple[str | None, str | None]:
    """Leave ordinary questions to RAG-backed chat, including citation requests."""
    normalized = task.strip().lower()
    supplied = params or {}
    if any(key in supplied for fields in _SURVIVAL_INPUTS.values() for key in fields) or (
        "x" in supplied and "y" in supplied
    ):
        method = _survival_method(normalized, supplied)
        if method:
            return "r-survival", f"r.survival.{method}"
        if any(pattern.search(normalized) for pattern in _SURVIVAL_METHODS.values()):
            return None, None
    for plugin, action, required, pattern in _ROUTES:
        if all(supplied.get(key) is not None for key in required) and re.search(
            rf"(?!(?<=[a-z])(?=[a-z]))(?:{pattern})(?!(?<=[a-z])(?=[a-z]))", normalized
        ):
            return plugin, action
    if (_FIGURE.search(normalized) and ("data_path" in supplied or "task" in supplied)) or (
        normalized in {"画图", "绘图", "图表", "可视化", "plot", "figure", "chart"}
    ):
        return "figure", "figure.workflow"
    return None, None
