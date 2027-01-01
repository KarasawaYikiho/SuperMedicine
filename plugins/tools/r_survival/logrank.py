"""Log-rank comparison of two survival curves."""

from __future__ import annotations

import math
from dataclasses import dataclass

from plugins.tools._common import survival_counts, validate_survival_sample


@dataclass
class LogRankResult:
    """Log-Rank 检验结果"""

    statistic: float
    p_value: float
    df: int
    median_group1: float | None
    median_group2: float | None


def logrank_test(
    times1: list[float],
    events1: list[int],
    times2: list[float],
    events2: list[int],
) -> LogRankResult:
    """
    两组 Log-rank 检验

    Args:
        times1: 第一组观察时间
        events1: 第一组事件指示
        times2: 第二组观察时间
        events2: 第二组事件指示

    Returns:
        LogRankResult 包含检验统计量和 p 值
    """
    validate_survival_sample(times1, events1, label="group 1")
    validate_survival_sample(times2, events2, label="group 2")

    n1 = len(times1)
    n2 = len(times2)

    # 合并所有时间点
    deaths1, censored1 = survival_counts(times1, events1)
    deaths2, censored2 = survival_counts(times2, events2)
    all_times = sorted(deaths1.keys() | deaths2.keys() | censored1.keys() | censored2.keys())

    # 计算观察-期望统计量
    o_minus_e = 0.0
    variance = 0.0

    at_risk1 = n1
    at_risk2 = n2

    for t in all_times:
        # 在时间 t 的事件数
        d1, d2 = deaths1[t], deaths2[t]
        d = d1 + d2

        # 在时间 t 的风险集
        n = at_risk1 + at_risk2

        if n > 0:
            # 期望事件数
            e1 = d * at_risk1 / n
            o_minus_e += d1 - e1

            # 方差
            if n > 1:
                variance += d * at_risk1 * at_risk2 * (n - d) / (n * n * (n - 1))

        # 更新风险集（移除事件和删失）
        at_risk1 -= d1 + censored1[t]
        at_risk2 -= d2 + censored2[t]

    # 卡方统计量
    if variance <= 0:
        raise ValueError("log-rank requires a positive variance across groups")
    chi2 = o_minus_e**2 / variance

    # p 值（自由度为 1 的卡方分布）
    p_value = math.erfc(math.sqrt(chi2 / 2))

    # 计算中位生存时间
    from .kaplan_meier import kaplan_meier

    km1 = kaplan_meier(times1, events1)
    km2 = kaplan_meier(times2, events2)

    return LogRankResult(
        statistic=round(chi2, 4),
        p_value=p_value,
        df=1,
        median_group1=km1.median_survival,
        median_group2=km2.median_survival,
    )
