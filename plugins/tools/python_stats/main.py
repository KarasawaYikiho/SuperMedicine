"""Python statistics plugin prototype.

Current contract: this module exposes deterministic interface/test paths for
basic statistics actions. The implementations are intentionally lightweight and
must not be described as production-grade, clinical-grade, or regulatory-grade
statistics.
"""

from __future__ import annotations

import math
from typing import Any

from plugins.base_plugin import plugin_result
from plugins.tools._common import (
    as_float_groups,
    as_float_list,
)


MEDICAL_BOUNDARY = (
    "Current-stage SuperMedicine output: prototype/interface test path only; "
    "not production/clinical medical advice and not clinical-grade statistics; "
    "requires expert review before any research, regulatory, or clinical use."
)

STATISTICS_BOUNDARY = (
    "Current phase provides interfaces, deterministic contract tests, and "
    "prototype calculations only; no production-grade or clinical-grade "
    "statistical accuracy is promised; no production-grade statistical guarantee."
)

ACTION_CONTRACTS: dict[str, dict[str, Any]] = {
    "stats.descriptive": {
        "required_params": {"data": "list[number]"},
        "output_fields": ["count", "mean", "std", "min", "max", "median"],
        "prototype": True,
    },
    "stats.ttest": {
        "required_params": {"group1": "list[number]", "group2": "list[number]"},
        "output_fields": ["statistic", "p_value", "degrees_of_freedom", "effect_size"],
        "prototype": True,
    },
    "stats.anova": {
        "required_params": {"groups": "list[list[number]]"},
        "output_fields": ["f_statistic", "p_value", "df_between", "df_within"],
        "prototype": True,
    },
    "stats.regression": {
        "required_params": {
            "x": "list[number]",
            "y": "list[number]",
            "same_length": True,
        },
        "output_fields": ["slope", "intercept", "r_squared", "n"],
        "prototype": True,
    },
}

DEFAULT_PARAMS: dict[str, dict[str, Any]] = {
    "stats.descriptive": {"data": [1, 2, 3, 4, 5]},
    "stats.ttest": {"group1": [1, 2, 3, 4, 5], "group2": [2, 3, 4, 5, 6]},
    "stats.anova": {"groups": [[1, 2, 3], [2, 3, 4]]},
    "stats.regression": {"x": [1, 2, 3, 4, 5], "y": [2, 4, 6, 8, 10]},
}


def descriptive(data: list[float]) -> dict[str, float]:
    """描述性统计"""
    n = len(data)
    if n == 0:
        return {"count": 0, "mean": 0, "std": 0, "min": 0, "max": 0, "median": 0}

    mean = math.fsum(data) / n
    sorted_data = sorted(data)
    if n % 2 == 0:
        median = (sorted_data[n // 2 - 1] + sorted_data[n // 2]) / 2
    else:
        median = sorted_data[n // 2]

    variance = sum((x - mean) ** 2 for x in data) / (n - 1) if n > 1 else 0
    std = math.sqrt(variance)

    return {
        "count": n,
        "mean": round(mean, 4),
        "std": round(std, 4),
        "min": sorted_data[0],
        "max": sorted_data[-1],
        "median": round(median, 4),
    }


def ttest(group1: list[float], group2: list[float]) -> dict[str, float | str]:
    """独立样本 T 检验（Welch'S T-Test）"""
    n1, n2 = len(group1), len(group2)
    if n1 < 2 or n2 < 2:
        return {"statistic": 0, "p_value": 1.0, "error": "样本量不足"}

    mean1 = math.fsum(group1) / n1
    mean2 = math.fsum(group2) / n2
    var1 = sum((x - mean1) ** 2 for x in group1) / (n1 - 1)
    var2 = sum((x - mean2) ** 2 for x in group2) / (n2 - 1)

    se = math.sqrt(var1 / n1 + var2 / n2)
    if se == 0:
        return {"error": "Welch t-test is undefined when both groups have zero variance"}

    t_stat = (mean1 - mean2) / se

    # Welch–Satterthwaite degrees of freedom, with the two-sided Student tail.
    scaled_variances = (var1 / n1 / (se * se), var2 / n2 / (se * se))
    df = 1 / sum(
        weight * weight / (n - 1)
        for weight, n in zip(scaled_variances, (n1, n2))
    )
    p_value = _regularized_beta(df / (df + t_stat * t_stat), df / 2, 0.5)

    # Cohen's d
    pooled_std = math.sqrt(((n1 - 1) * var1 + (n2 - 1) * var2) / (n1 + n2 - 2))
    effect_size = (mean1 - mean2) / pooled_std if pooled_std > 0 else 0

    return {
        "statistic": round(t_stat, 4),
        "p_value": p_value,
        "degrees_of_freedom": df,
        "effect_size": round(effect_size, 4),
    }


def anova(*groups: list[float]) -> dict[str, float | str]:
    """单因素方差分析"""
    k = len(groups)
    if k < 2 or any(not group for group in groups):
        return {"error": "ANOVA requires at least two non-empty groups"}

    totals = [math.fsum(group) for group in groups]
    n_total = sum(map(len, groups))
    grand_mean = math.fsum(totals) / n_total

    # 组间平方和
    ss_between = 0.0
    ss_within = 0.0
    for g, total in zip(groups, totals):
        g_mean = total / len(g)
        ss_between += len(g) * (g_mean - grand_mean) ** 2
        ss_within += sum((x - g_mean) ** 2 for x in g)

    df_between = k - 1
    df_within = n_total - k

    if df_within <= 0 or ss_within == 0:
        return {"error": "ANOVA requires positive residual degrees of freedom and variance"}

    ms_between = ss_between / df_between
    ms_within = ss_within / df_within
    f_stat = ms_between / ms_within

    # Evaluate the upper F tail directly to avoid cancellation near zero.
    p_value = _regularized_beta(
        df_within / (df_within + df_between * f_stat),
        df_within / 2,
        df_between / 2,
    )

    return {
        "f_statistic": round(f_stat, 4),
        "p_value": p_value,
        "df_between": df_between,
        "df_within": df_within,
    }


def regression(x: list[float], y: list[float]) -> dict[str, float | str]:
    """简单线性回归"""
    n = len(x)
    if n != len(y):
        return {"error": "x and y must have the same length"}
    if n < 2:
        return {"error": "样本量不足"}

    mean_x = math.fsum(x) / n
    mean_y = math.fsum(y) / n

    ss_xy = math.fsum((xi - mean_x) * (yi - mean_y) for xi, yi in zip(x, y))
    ss_xx = sum((xi - mean_x) ** 2 for xi in x)
    ss_yy = sum((yi - mean_y) ** 2 for yi in y)

    if ss_xx == 0:
        return {"error": "x 方差为 0"}

    slope = ss_xy / ss_xx
    intercept = mean_y - slope * mean_x

    # With an intercept, R² equals the squared centered correlation. Avoid
    # reconstructing fitted values at a potentially very large x offset.
    r_squared = min(1.0, slope * (ss_xy / ss_yy)) if ss_yy > 0 else 0

    return {
        "slope": round(slope, 4),
        "intercept": round(intercept, 4),
        "r_squared": round(r_squared, 4),
        "n": n,
    }


def execute(
    action: str,
    params: dict[str, Any] | None = None,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """真实执行 Python 统计插件动作（当前阶段接口，不承诺生产级统计）。"""
    params = params or {}
    metadata = {
        "medical_boundary": MEDICAL_BOUNDARY,
        "statistics_boundary": STATISTICS_BOUNDARY,
        "prototype_only": True,
        "not_for_clinical_decision": True,
        "requires_human_review": True,
        "resource": "local-python-statistics",
        "contract": {
            "stage": "prototype-interface-tests-only",
            "actions": ACTION_CONTRACTS,
            "default_params_are_smoke_test_fixtures": True,
        },
        "audit": {
            "interface_only": True,
            "prototype_path": True,
            "context_keys": sorted((context or {}).keys()),
        },
    }
    demo = params.get("demo") is True
    metadata["demo_fixture"] = demo
    try:
        if demo and set(params) != {"demo"}:
            raise ValueError("demo mode cannot be combined with user-supplied data")
        if demo:
            params = DEFAULT_PARAMS.get(action, {})
        if action == "stats.descriptive":
            data = _finite_sample(params.get("data"), "data")
            result: dict[str, Any] = descriptive(data)
        elif action == "stats.ttest":
            result = ttest(
                _finite_sample(params.get("group1"), "group1"),
                _finite_sample(params.get("group2"), "group2"),
            )
        elif action == "stats.anova":
            groups = as_float_groups(params.get("groups"), "groups")
            for index, group in enumerate(groups):
                _validate_finite_sample(group, f"groups[{index}]")
            result = anova(*groups)
        elif action == "stats.regression":
            x = _finite_sample(params.get("x"), "x")
            y = _finite_sample(params.get("y"), "y")
            result = regression(x, y)
        else:
            return plugin_result(
                status="plugin_error",
                plugin="python-stats",
                action=action,
                error=f"Unsupported python-stats action: {action}",
                metadata=metadata,
            )
        if result.get("error"):
            raise ValueError(str(result["error"]))
        if any(
            isinstance(value, (int, float)) and not math.isfinite(value)
            for value in result.values()
        ):
            raise ValueError("computed result is not finite")
    except (TypeError, ValueError, ArithmeticError) as exc:
        return plugin_result(
            status="plugin_error",
            plugin="python-stats",
            action=action,
            error=f"Invalid python-stats input: {exc}",
            metadata=metadata,
        )

    return plugin_result(
        status="success",
        plugin="python-stats",
        action=action,
        output=result,
        metadata=metadata,
    )


def _finite_sample(value: Any, name: str) -> list[float]:
    sample = as_float_list(value, name)
    _validate_finite_sample(sample, name)
    return sample


def _validate_finite_sample(sample: list[float], name: str) -> None:
    if not sample or any(not math.isfinite(value) for value in sample):
        raise ValueError(f"{name} must contain finite numbers and must not be empty")


def _beta_fraction(a: float, b: float, x: float) -> float:
    """Evaluate the incomplete-beta continued fraction by modified Lentz iteration."""
    tiny = 1e-300

    def safe(value: float) -> float:
        return value if abs(value) > tiny else math.copysign(tiny, value)

    c = 1.0
    d = 1 / safe(1 - (a + b) * x / (a + 1))
    result = d
    for m in range(1, 1001):
        m2 = 2 * m
        coefficients = (
            m * (b - m) * x / ((a + m2 - 1) * (a + m2)),
            -(a + m) * (a + b + m) * x / ((a + m2) * (a + m2 + 1)),
        )
        for coefficient in coefficients:
            d = 1 / safe(1 + coefficient * d)
            c = safe(1 + coefficient / c)
            delta = d * c
            result *= delta
        if abs(delta - 1) < 3e-14:
            return result
    raise ArithmeticError("incomplete beta did not converge")


def _regularized_beta(x: float, a: float, b: float) -> float:
    """Return Iₓ(a,b), reflecting only when it improves convergence."""
    if x <= 0:
        return 0.0
    if x >= 1:
        return 1.0
    factor = math.exp(
        math.lgamma(a + b) - math.lgamma(a) - math.lgamma(b)
        + a * math.log(x) + b * math.log1p(-x)
    )
    if x < (a + 1) / (a + b + 2):
        value = factor * _beta_fraction(a, b, x) / a
    else:
        value = 1 - factor * _beta_fraction(b, a, 1 - x) / b
    return min(1.0, max(0.0, value))
