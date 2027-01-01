"""Kaplan-Meier survival estimates with event and censoring counts."""

from __future__ import annotations

import math
from dataclasses import dataclass

from plugins.tools._common import survival_counts, validate_survival_sample


@dataclass
class KMSurvivalPoint:
    """生存曲线数据点"""

    time: float
    survival_prob: float
    confidence_lower: float
    confidence_upper: float
    at_risk: int
    events: int
    censored: int


@dataclass
class KMResult:
    """Kaplan-Meier 分析结果"""

    time_points: list[KMSurvivalPoint]
    median_survival: float | None
    total_subjects: int
    total_events: int


def kaplan_meier(times: list[float], events: list[int]) -> KMResult:
    """
    Kaplan-Meier 生存曲线估计

    Args:
        times: 观察时间列表
        events: 事件指示列表 (1=事件发生, 0=删失)

    Returns:
        KMResult 包含生存曲线数据点和中位生存时间
    """
    validate_survival_sample(times, events)

    n = len(times)

    deaths, censored = survival_counts(times, events)

    # 计算每个时间点的生存概率
    survival_prob = 1.0
    at_risk = n
    result_points = []
    greenwood_var = 0.0

    median_survival = None
    for t in sorted(deaths.keys() | censored.keys()):
        d, c = deaths[t], censored[t]
        if not d:
            at_risk -= c
            continue
        # Individuals censored at t are still at risk for events at t.
        survival_prob *= (at_risk - d) / at_risk
        if at_risk > d:
            greenwood_var += d / (at_risk * (at_risk - d))
        if median_survival is None and (
            survival_prob <= 0.5 or math.isclose(survival_prob, 0.5, rel_tol=1e-12)
        ):
            median_survival = t

        # Normal interval using Greenwood's standard error.
        se = math.sqrt(greenwood_var) * survival_prob if greenwood_var > 0 else 0
        ci_lower = max(0, survival_prob - 1.96 * se)
        ci_upper = min(1, survival_prob + 1.96 * se)

        result_points.append(
            KMSurvivalPoint(
                time=t,
                survival_prob=round(survival_prob, 4),
                confidence_lower=round(ci_lower, 4),
                confidence_upper=round(ci_upper, 4),
                at_risk=at_risk,
                events=d,
                censored=c,
            )
        )

        at_risk -= d + c

    total_events = sum(events)

    return KMResult(
        time_points=result_points,
        median_survival=median_survival,
        total_subjects=n,
        total_events=total_events,
    )
