#!/usr/bin/env python3
"""Lightweight Python mainstream data-analysis workspace tool."""

from __future__ import annotations

import argparse
import csv
import importlib.util
import json
import math
import statistics
import sys
from functools import lru_cache
from pathlib import Path
from typing import Any, cast


MISSING = {"", "na", "n/a", "nan", "null", "none", "."}
OPTIONAL_PACKAGES = {
    "random-forest": ["sklearn"],
    "gradient-boosting": ["sklearn", "xgboost", "lightgbm"],
}


def _sample_rows() -> list[dict[str, str]]:
    return [
        {"x1": "1", "x2": "2", "group": "A", "target": "0", "date": "2024-01-01"},
        {"x1": "2", "x2": "3", "group": "A", "target": "0", "date": "2024-01-02"},
        {"x1": "3", "x2": "5", "group": "B", "target": "1", "date": "2024-01-03"},
        {"x1": "4", "x2": "8", "group": "B", "target": "1", "date": "2024-01-04"},
        {"x1": "5", "x2": "13", "group": "B", "target": "1", "date": "2024-01-05"},
    ]


def _read_rows(path: str | None) -> list[dict[str, str]]:
    if path is None:
        return _sample_rows()
    input_path = Path(path)
    if not input_path.is_file():
        raise ValueError(f"input file not found: {path}")
    with input_path.open("r", encoding="utf-8-sig", newline="") as handle:
        sample = handle.read(4096)
        handle.seek(0)
        try:
            dialect = csv.Sniffer().sniff(sample, delimiters=",\t;")
        except csv.Error:
            dialect = csv.excel_tab if input_path.suffix.lower() in (".tsv", ".tab") else csv.excel
        reader = csv.DictReader(handle, dialect=dialect, strict=True)
        headers = reader.fieldnames or []
        if not headers or len(set(headers)) != len(headers) or any(not name.strip() for name in headers):
            raise ValueError("expected unique non-empty column names")
        rows = []
        for row in reader:
            if None in row or None in row.values():
                raise ValueError(f"wrong column count on line {reader.line_num}")
            rows.append(row)
        if not rows:
            raise ValueError("input has no data rows")
        return rows


def _is_missing(value: Any) -> bool:
    return value is None or str(value).strip().lower() in MISSING


def _float(value: Any) -> float | None:
    # float() already accepts whitespace. Avoid normalizing every numeric
    # cell twice; reject non-numbers and non-finite values identically.
    if not isinstance(value, str):
        value = str(value)
    if not value or (value[0].isalpha() and value[0].isascii()):
        return None
    try:
        result = float(value)
    except ValueError:
        return None
    return result if math.isfinite(result) else None


def _numeric_columns(
    rows: list[dict[str, str]], requested: str | None, *, aligned: bool = False,
    limit: int | None = None, parsed: dict[str, list[float | None]] | None = None,
) -> dict[str, list[float]]:
    names = [name.strip() for name in requested.split(",")] if requested else list(rows[0])
    if len(set(names)) != len(names) or any(name not in rows[0] for name in names):
        raise ValueError("unknown or duplicate column name")
    selected: dict[str, list[float | None]] = {}
    for name in names:
        if parsed is not None and name in parsed:
            values = parsed[name]
        else:
            values = [_float(row[name]) for row in rows]
            if parsed is not None:
                parsed[name] = values
        if any(value is not None for value in values):
            selected[name] = values
        elif requested:
            raise ValueError(f"no numeric observations in column: {name}")
        if limit and len(selected) == limit:
            break
    if not selected:
        raise ValueError("no numeric columns found for analysis")
    if all(None not in col for col in selected.values()):
        if aligned and len(rows) < 2:
            raise ValueError("at least two complete numeric rows are required")
        return cast(dict[str, list[float]], selected)
    if not aligned:
        return {name: [v for v in values if v is not None] for name, values in selected.items()}

    # A paired observation must originate from the same input row. Dropping
    # missing cells independently can silently correlate different subjects.
    cols: dict[str, list[float]] = {name: [] for name in selected}
    for row_values in zip(*selected.values()):
        if None not in row_values:
            for col, value in zip(cols.values(), row_values):
                if value is not None:
                    col.append(value)
    if len(next(iter(cols.values()))) < 2:
        raise ValueError("at least two complete numeric rows are required")
    return cols


def _mean(values: list[float]) -> float:
    return statistics.fmean(values)


def _variance(values: list[float]) -> float:
    if len(values) < 2:
        return 0.0
    center = _mean(values)
    return math.fsum((v - center) ** 2 for v in values) / (len(values) - 1)


def descriptive(cols: dict[str, list[float]]) -> dict[str, Any]:
    return {
        name: {
            "count": len(values),
            "mean": _mean(values),
            "std": math.sqrt(_variance(values)),
            "min": min(values),
            "median": statistics.median(values),
            "max": max(values),
        }
        for name, values in cols.items()
    }


def missing(rows: list[dict[str, str]], names: list[str] | None = None) -> dict[str, Any]:
    total = len(rows)
    result = {}
    for name in names if names is not None else rows[0]:
        count = sum(_is_missing(row[name]) for row in rows)
        result[name] = {"missing": count, "missing_rate": count / total}
    return result


def scale(cols: dict[str, list[float]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for name, values in cols.items():
        mean = _mean(values)
        std = math.sqrt(_variance(values)) or 1.0
        low, high = min(values), max(values)
        span = (high - low) or 1.0
        result[name] = {
            "z_score": [(value - mean) / std for value in values],
            "min_max": [(value - low) / span for value in values],
        }
    return result


def _pearson(a: list[float], b: list[float]) -> float:
    if len(a) != len(b) or len(a) < 2:
        raise ValueError("correlation requires paired observations")
    return statistics.correlation(a, b)


def _ranks(values: list[float]) -> list[float]:
    order = sorted(range(len(values)), key=values.__getitem__)
    ranks = [0.0] * len(values)
    # Most measurements are distinct. Average only actual tie runs, with
    # no per-observation sublists or repeated scans of equal values.
    start = 0
    for pos, index in enumerate(order):
        if pos and values[index] != values[order[start]]:
            if pos - start > 1:
                rank = (start + pos + 1) / 2
                for i in range(start, pos):
                    ranks[order[i]] = rank
            start = pos
        ranks[index] = pos + 1.0
    if len(order) - start > 1:
        rank = (start + len(order) + 1) / 2
        for i in range(start, len(order)):
            ranks[order[i]] = rank
    return ranks


def _pair_name(a: str, b: str, separator: str) -> str:
    """Escape delimiters so distinct pairs cannot overwrite each other."""
    def escape(value: str) -> str:
        return value.replace("\\", "\\\\").replace(separator, "\\" + separator)
    return escape(a) + separator + escape(b)


def correlation(cols: dict[str, list[float]]) -> dict[str, Any]:
    names = list(cols)
    if len(names) < 2:
        raise ValueError("correlation requires at least two columns")
    ranks = {name: _ranks(cols[name]) for name in names}
    return {
        _pair_name(a, b, ":"): {
            "n": len(cols[a]),
            "pearson": _pearson(cols[a], cols[b]),
            "spearman": _pearson(ranks[a], ranks[b]),
        }
        for i, a in enumerate(names)
        for b in names[i + 1 :]
    }


def linear_regression(cols: dict[str, list[float]]) -> dict[str, Any]:
    names = list(cols)
    if len(names) < 2:
        raise ValueError("linear-regression requires at least two numeric columns")
    x, y = cols[names[0]], cols[names[1]]
    mx, my = _mean(x), _mean(y)
    ssx = math.fsum((v - mx) ** 2 for v in x)
    if ssx == 0:
        raise ValueError("predictor variance is zero")
    slope = math.fsum((xi - mx) * (yi - my) for xi, yi in zip(x, y)) / ssx
    intercept = my - slope * mx
    ss_res = math.fsum(((yi - my) - slope * (xi - mx)) ** 2 for xi, yi in zip(x, y))
    ss_tot = math.fsum((yi - my) ** 2 for yi in y)
    return {
        "n": len(x),
        "x": names[0],
        "y": names[1],
        "slope": slope,
        "intercept": intercept,
        "r_squared": 1 - ss_res / ss_tot if ss_tot else 0,
    }


def logistic_regression(cols: dict[str, list[float]]) -> dict[str, Any]:
    names = list(cols)
    if len(names) < 2:
        raise ValueError(
            "logistic-regression requires predictor and binary target columns"
        )
    x, y = cols[names[0]], cols[names[1]]
    if set(y) != {0.0, 1.0}:
        raise ValueError("logistic-regression requires both binary classes (0 and 1)")
    center, spread = _mean(x), math.sqrt(_variance(x))
    if not spread:
        raise ValueError("predictor variance is zero")
    z = [(v - center) / spread for v in x]
    b0 = b1 = 0.0
    # Two-parameter Newton iteration on a standardized predictor. Return
    # coefficients on the input scale; never label separation as convergence.
    for iteration in range(1, 51):
        g0 = g1 = h00 = h01 = h11 = 0.0
        for xi, yi in zip(z, y):
            score = b0 + b1 * xi
            exp = math.exp(-abs(score))
            prob = (1 if score >= 0 else exp) / (1 + exp)
            weight = prob * (1 - prob)
            g0 += yi - prob
            g1 += (yi - prob) * xi
            h00 += weight
            h01 += weight * xi
            h11 += weight * xi * xi
        determinant = h00 * h11 - h01 * h01
        if determinant <= 1e-14:
            break
        d0 = (h11 * g0 - h01 * g1) / determinant
        d1 = (h00 * g1 - h01 * g0) / determinant
        b0 += d0
        b1 += d1
        if max(abs(d0), abs(d1)) < 1e-8:
            return {
                "predictor": names[0], "target": names[1], "n": len(x),
                "intercept": b0 - b1 * center / spread, "coefficient": b1 / spread,
                "converged": True, "iterations": iteration,
            }
    raise ValueError("logistic-regression did not converge; check separation")


def pca(cols: dict[str, list[float]]) -> dict[str, Any]:
    names = list(cols)[:2]
    if len(names) < 2:
        raise ValueError("pca requires at least two numeric columns")
    a, b = cols[names[0]], cols[names[1]]
    n = len(a)
    if n < 2 or n != len(b):
        raise ValueError("pca requires at least two complete rows")
    va, vb = _variance(a), _variance(b)
    ma, mb = _mean(a), _mean(b)
    cov = math.fsum((x - ma) * (y - mb) for x, y in zip(a, b)) / (n - 1)
    trace = va + vb
    if not trace:
        raise ValueError("pca requires non-constant data")
    disc = math.hypot(va - vb, 2 * cov)
    eig1, eig2 = (trace + disc) / 2, max(0.0, (trace - disc) / 2)
    return {
        "columns": names,
        "n": n,
        "explained_variance": [eig1, eig2],
        "explained_variance_ratio": [
            eig1 / trace if trace else 0,
            eig2 / trace if trace else 0,
        ],
    }


def kmeans(cols: dict[str, list[float]], k: int = 2) -> dict[str, Any]:
    names = list(cols)[:2]
    if len(names) != 2:
        raise ValueError("kmeans requires two numeric columns")
    points = list(zip(cols[names[0]], cols[names[1]]))
    if type(k) is not int or not 2 <= k <= min(len(points), 256):
        raise ValueError("invalid cluster count")
    centers: list[list[float]] = []
    distinct: set[tuple[float, float]] = set()
    for point in points:
        if point not in distinct:
            distinct.add(point)
            centers.append(list(point))
        if len(centers) == k:
            break
    if len(centers) < k:
        raise ValueError("insufficient distinct observations")
    labels: list[int] = []
    for _ in range(100):
        new_labels = []
        sums = [[0.0, 0.0] for _ in centers]
        counts = [0] * k
        x0, y0 = centers[0]
        x1, y1 = centers[1]
        others = centers[2:]
        for x, y in points:
            dx, dy = x - x0, y - y0
            nearest = dx * dx + dy * dy
            dx, dy = x - x1, y - y1
            second = dx * dx + dy * dy
            best = 0
            if second < nearest:
                best, nearest = 1, second
            if others:
                for i, (cx, cy) in enumerate(others, 2):
                    dx, dy = x - cx, y - cy
                    distance = dx * dx + dy * dy
                    if distance < nearest:
                        best, nearest = i, distance
            if not math.isfinite(nearest):
                raise ValueError("invalid KMeans distance; scale the input first")
            new_labels.append(best)
            sums[best][0] += x
            sums[best][1] += y
            counts[best] += 1
        if 0 in counts:
            raise ValueError("KMeans produced an empty cluster")
        if labels == new_labels:
            return {"columns": names, "k": k, "centers": centers, "labels": labels}
        labels = new_labels
        for i, count in enumerate(counts):
            if count:
                centers[i] = [sums[i][0] / count, sums[i][1] / count]
    raise ValueError("KMeans did not converge")


def hierarchical(cols: dict[str, list[float]], pairs: dict[str, Any] | None = None) -> dict[str, Any]:
    names = list(cols)
    if pairs is None:
        pairs = correlation(cols)
    return {
        "method": "correlation-distance summary",
        "columns": names,
        "nearest_pairs": sorted(
            pairs.items(), key=lambda item: 1 - abs(item[1]["pearson"])
        )[:5],
    }


def time_series(
    cols: dict[str, list[float]], original: list[float | None] | None = None,
) -> dict[str, Any]:
    name, values = next(iter(cols.items()))
    series = original if original is not None else values
    left, right = [], []
    for a, b in zip(series, series[1:]):
        if a is not None and b is not None:
            left.append(a)
            right.append(b)
    try:
        lag = _pearson(left, right) if len(left) >= 2 else None
    except statistics.StatisticsError:
        lag = None  # A constant sequence has undefined correlation.
    return {
        "column": name,
        "n": len(values),
        "mean": _mean(values),
        "adjacent_pairs": len(left),
        "first_difference_mean": statistics.fmean(b - a for a, b in zip(left, right)) if left else None,
        "lag1_autocorrelation": lag,
    }


def t_test(cols: dict[str, list[float]]) -> dict[str, Any]:
    values = next(iter(cols.values()))
    mid = len(values) // 2
    a, b = values[:mid], values[mid:]
    if len(a) < 2 or len(b) < 2:
        raise ValueError(
            "t-test requires at least two observations in each split group"
        )
    se = math.sqrt(_variance(a) / len(a) + _variance(b) / len(b))
    if not se:
        raise ValueError("both groups have zero variance")
    stat = (_mean(a) - _mean(b)) / se
    return {
        "test": "Welch t-test normal approximation",
        "groups": "first and second halves of nonmissing values",
        "statistic": stat,
        "p_value_approx": math.erfc(abs(stat) / math.sqrt(2)),
    }


def chi_square(rows: list[dict[str, str]], names: list[str]) -> dict[str, Any]:
    if len(names) < 2 or any(name not in rows[0] for name in names[:2]) or names[0] == names[1]:
        raise ValueError("chi-square requires two distinct categorical columns")
    names = names[:2]
    table: dict[tuple[str, str], int] = {}
    row_totals: dict[str, int] = {}
    col_totals: dict[str, int] = {}
    for row in rows:
        a, b = row[names[0]], row[names[1]]
        if _is_missing(a) or _is_missing(b):
            continue
        table[a, b] = table.get((a, b), 0) + 1
        row_totals[a] = row_totals.get(a, 0) + 1
        col_totals[b] = col_totals.get(b, 0) + 1
    if min(len(row_totals), len(col_totals)) < 2:
        raise ValueError("chi-square requires variation in both columns")
    n = sum(row_totals.values())
    # Sum O^2/E - N avoids materializing the full Cartesian product.
    stat = math.fsum(v * v * n / (row_totals[a] * col_totals[b]) for (a, b), v in table.items()) - n
    return {
        "test": "Pearson chi-square", "columns": names, "n": n,
        "statistic": max(0.0, stat), "df": (len(row_totals) - 1) * (len(col_totals) - 1),
        "observed": {_pair_name(a, b, "|"): v for (a, b), v in table.items()},
    }


def anova(rows: list[dict[str, str]], value_col: str, group_col: str) -> dict[str, Any]:
    if group_col == value_col or any(name not in rows[0] for name in (group_col, value_col)):
        raise ValueError("anova requires a value column and a group column")
    groups: dict[str, list[float]] = {}
    for row in rows:
        value = _float(row[value_col])
        if value is not None and not _is_missing(row[group_col]):
            groups.setdefault(row[group_col], []).append(value)
    grand = statistics.fmean(v for values in groups.values() for v in values) if groups else 0.0
    ssb = ssw = 0.0
    for values in groups.values():
        center = _mean(values)
        ssb += len(values) * (center - grand) ** 2
        ssw += math.fsum((v - center) ** 2 for v in values)
    dfb = len(groups) - 1
    dfw = sum(map(len, groups.values())) - len(groups)
    if dfb < 1 or dfw < 1 or ssw == 0:
        raise ValueError("anova requires at least two groups and residual variance")
    return {
        "test": "one-way ANOVA", "group": group_col, "value": value_col,
        "df_between": dfb, "df_within": dfw, "f_statistic": (ssb / dfb) / (ssw / dfw),
    }


def optional_wrapper(kind: str) -> dict[str, Any]:
    missing = [
        pkg for pkg in OPTIONAL_PACKAGES[kind] if importlib.util.find_spec(pkg) is None
    ]
    return {
        "algorithm": kind,
        "optional": True,
        "status": "missing_optional_dependencies" if missing else "available",
        "missing_dependencies": missing,
    }


def run(
    kind: str, rows: list[dict[str, str]], columns: str | None, *, clusters: int | None = None,
) -> dict[str, Any]:
    if clusters is not None and (kind != "kmeans" or type(clusters) is not int or not 2 <= clusters <= 256):
        raise ValueError("clusters requires kmeans and an integer from 2 to 256")
    if kind in OPTIONAL_PACKAGES:
        if columns is not None:
            raise ValueError("dependency checks do not accept columns")
        return optional_wrapper(kind)
    if not rows:
        raise ValueError("input has no data rows")
    names = [name.strip() for name in columns.split(",")] if columns is not None else list(rows[0])
    if len(set(names)) != len(names) or any(name not in rows[0] for name in names):
        raise ValueError("unknown or duplicate column name")
    actions = {
        "descriptive": descriptive, "scale": scale, "correlation": correlation,
        "linear-regression": linear_regression, "logistic-regression": logistic_regression,
        "pca": pca, "kmeans": kmeans, "hierarchical-clustering": hierarchical,
        "time-series": time_series, "t-test": t_test,
    }
    # This cache lives for one report only. Several actions share exactly
    # the same complete rows, but single-column summaries must not lose rows.
    parsed: dict[str, list[float | None]] = {}

    @lru_cache(maxsize=4)
    def numeric(requested: str | None, aligned: bool = False, limit: int | None = None):
        return _numeric_columns(rows, requested, aligned=aligned, limit=limit, parsed=parsed)

    @lru_cache(maxsize=1)
    def correlations():
        return correlation(numeric(columns, True))

    def analyze(action: str) -> dict[str, Any]:
        if action == "missing":
            return missing(rows, names)
        paired = action in {"linear-regression", "logistic-regression", "pca", "kmeans"}
        if columns and (paired or action in {"anova", "chi-square"}) and len(names) != 2:
            raise ValueError(f"{action} expects two column names")
        if action == "chi-square":
            return chi_square(rows, names)
        if action == "anova":
            if columns:
                return anova(rows, names[0], names[1])
            selected = numeric(None)
            group = next((name for name in names if name not in selected), "")
            return anova(rows, next(iter(selected)), group)
        if action not in actions:
            raise ValueError(f"unsupported tool-kind: {action}")
        if action == "correlation":
            return correlations()
        if action == "hierarchical-clustering":
            return hierarchical(numeric(columns, True), correlations())
        if action in {"time-series", "t-test"}:
            if columns and kind != "all-light" and len(names) != 1:
                raise ValueError(f"{action} expects one column name")
            single = numeric(columns, False, 1)
            if action == "time-series":
                return time_series(single, parsed[next(iter(single))])
            return t_test(single)
        if action == "kmeans":
            return kmeans(numeric(columns, True, 2), k=clusters if clusters is not None else 2)
        if action == "logistic-regression" and not columns and "target" in names:
            predictor = next((name for name in numeric(None) if name != "target"), "")
            return logistic_regression(numeric(f"{predictor},target", True))
        cols = numeric(columns, True, 2) if paired else numeric(columns)
        return actions[action](cols)

    if kind == "all-light":
        result: dict[str, Any] = {}
        for name in (*actions, "missing", "chi-square", "anova"):
            try:
                result[name] = analyze(name)
            except (ValueError, ArithmeticError) as exc:
                result[name] = {"status": "unavailable", "error": str(exc)}
        return result
    return analyze(kind)


def main() -> int:
    parser = argparse.ArgumentParser(
        description="SuperMedicine lightweight Python data-analysis algorithms"
    )
    parser.add_argument("--input", default=None)
    parser.add_argument("--output", default=None)
    parser.add_argument("--tool-kind", default="all-light")
    parser.add_argument("--columns", default=None)
    parser.add_argument("--clusters", type=int, help="KMeans clusters (2-256, default 2)")
    parser.add_argument("--check-deps", action="store_true")
    args = parser.parse_args()
    if args.check_deps:
        print(json.dumps({"status": "ok", "packages": []}))
        return 0
    try:
        if args.output and Path(args.output).suffix.lower() != ".json":
            raise ValueError("expected a JSON output")
        payload = {
            "status": "ok",
            "demo": not args.input,
            "tool_kind": args.tool_kind,
            "result": run(args.tool_kind, _read_rows(args.input), args.columns, clusters=args.clusters),
        }
        text = json.dumps(payload, ensure_ascii=False, indent=2, allow_nan=False)
        if args.output:
            if args.input and (
                Path(args.input).resolve() == Path(args.output).resolve()
                or (Path(args.output).exists() and Path(args.input).samefile(args.output))
            ):
                raise ValueError("output would replace the input")
            Path(args.output).parent.mkdir(parents=True, exist_ok=True)
            Path(args.output).write_text(text + "\n", encoding="utf-8")
        else:
            print(text)
        return 0
    except Exception as exc:
        print(
            json.dumps({"status": "error", "error": str(exc)}, ensure_ascii=False),
            file=sys.stderr,
        )
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
