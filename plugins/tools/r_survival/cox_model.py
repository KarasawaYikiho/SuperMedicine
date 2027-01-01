"""Exploratory Cox proportional hazards fit using Breslow's method for ties."""

from __future__ import annotations

import math
from dataclasses import dataclass
from itertools import groupby

from plugins.tools._common import validate_survival_covariates, validate_survival_sample


@dataclass
class CoxResult:
    """An unconverged fit has no standard errors, intervals or p-values."""

    coefficients: list[float]
    hazard_ratios: list[float]
    standard_errors: list[float]
    confidence_intervals: list[tuple[float, float]]
    p_values: list[float]
    log_likelihood: float
    n_subjects: int
    n_events: int
    converged: bool = True


def _inverse_information(matrix: list[list[float]]) -> list[list[float]]:
    """Invert the full information matrix, rejecting unidentified predictors."""
    size = len(matrix)
    rows = [row + [float(i == j) for j in range(size)] for i, row in enumerate(matrix)]
    for i in range(size):
        pivot = rows[i][i]
        # Predictors have unit range. A non-positive or near-zero Schur
        # complement signals a singular or numerically unstable fit.
        if not math.isfinite(pivot) or pivot <= 1e-12:
            raise ValueError("Cox information is singular; check collinearity or separation")
        rows[i] = [v / pivot for v in rows[i]]
        for j in range(size):
            if i != j:
                factor = rows[j][i]
                rows[j] = [v - factor * w for v, w in zip(rows[j], rows[i])]
    return [row[size:] for row in rows]


def _evaluate(
    beta: list[float],
    rows: list[tuple[float, int, tuple[float, ...]]],
) -> tuple[float, list[float], list[list[float]]]:
    """Accumulate each risk set once, from latest observation to earliest."""
    size = len(beta)
    gradient = [0.0] * size
    information = [[0.0] * size for _ in beta]
    first = [0.0] * size
    second = [[0.0] * size for _ in beta]
    log_likelihood = total = 0.0
    offset = -math.inf
    for _, group in groupby(rows, key=lambda row: row[0]):
        failures = 0
        for _, event, predictors in group:
            score = math.fsum(b * x for b, x in zip(beta, predictors))
            if score > offset:
                # Rescale earlier contributions before adding a larger score.
                factor = math.exp(offset - score)
                total *= factor
                for i in range(size):
                    first[i] *= factor
                    for j in range(size):
                        second[i][j] *= factor
                offset = score
            weight = math.exp(score - offset)
            total += weight
            for i, x in enumerate(predictors):
                first[i] += weight * x
                for j, y in enumerate(predictors):
                    second[i][j] += weight * x * y
                if event:
                    gradient[i] += x
            if event:
                failures += 1
                log_likelihood += score
        if failures:
            log_likelihood -= failures * (offset + math.log(total))
            means = [value / total for value in first]
            for i, x_mean in enumerate(means):
                gradient[i] -= failures * x_mean
                for j, y_mean in enumerate(means):
                    information[i][j] += failures * (second[i][j] / total - x_mean * y_mean)
    return log_likelihood, gradient, information


def cox_ph(
    times: list[float],
    events: list[int],
    covariates: list[list[float]],
) -> CoxResult:
    """Fit a Cox model with one list of observations per covariate."""
    validate_survival_sample(times, events)
    validate_survival_covariates(covariates, len(times))
    if not any(events):
        raise ValueError("Cox regression requires observed events")

    scales = [max(col) - min(col) for col in covariates]
    if any(not scale or not math.isfinite(scale) for scale in scales):
        raise ValueError("Cox covariates require finite, non-zero variation")
    scaled = []
    for col, scale in zip(covariates, scales):
        low = min(col)
        scaled.append([(x - low) / scale for x in col])
    rows = sorted(zip(times, events, zip(*scaled)), key=lambda row: row[0], reverse=True)

    beta = [0.0] * len(covariates)
    log_lik, gradient, information = _evaluate(beta, rows)
    converged = False
    errors: list[float] = []
    for _ in range(25):
        inverse = _inverse_information(information)
        step = [math.fsum(v * g for v, g in zip(row, gradient)) for row in inverse]
        magnitude = max(map(abs, step))
        if magnitude < 1e-8:
            converged = True
            errors = [math.sqrt(row[i]) / scales[i] for i, row in enumerate(inverse)]
            break
        # A small score alone does not imply convergence under separation.
        fraction = min(1.0, 4.0 / magnitude)
        for _ in range(20):
            candidate = [b + fraction * d for b, d in zip(beta, step)]
            trial = _evaluate(candidate, rows)
            if trial[0] >= log_lik - 1e-12:
                beta = candidate
                log_lik, gradient, information = trial
                break
            fraction /= 2
        else:
            break

    coefficients = [b / scale for b, scale in zip(beta, scales)]
    return CoxResult(
        coefficients=coefficients,
        hazard_ratios=[math.exp(b) for b in coefficients],
        standard_errors=errors,
        confidence_intervals=[
            (math.exp(b - 1.96 * se), math.exp(b + 1.96 * se))
            for b, se in zip(coefficients, errors)
        ],
        p_values=[
            math.erfc(abs(b / se) / math.sqrt(2)) for b, se in zip(coefficients, errors)
        ],
        log_likelihood=log_lik,
        n_subjects=len(times),
        n_events=sum(events),
        converged=converged,
    )
