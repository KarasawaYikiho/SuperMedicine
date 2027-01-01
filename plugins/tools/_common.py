"""Shared helper utilities for tool plugins."""

from __future__ import annotations

import math
from collections import Counter
from typing import Any


def param_or_default(params: dict[str, Any], key: str, default: Any = None) -> Any:
    """Extract a parameter value from params, falling back to default.

    Args:
        params: Parameter dictionary to search.
        key: Key to look up in *params*.
        default: Value returned when *key* is absent.

    Returns:
        The value associated with *key*, or *default* if missing.
    """
    if key in params:
        return params[key]
    return default


def as_float_list(value: Any, name: str) -> list[float]:
    """Convert a value to a list of floats, raising ValueError on failure.

    Args:
        value: Expected to be a list of numeric values.
        name: Human-readable label used in the error message.

    Returns:
        A ``list[float]`` converted from *value*.

    Raises:
        ValueError: If *value* is not a list.
    """
    if not isinstance(value, list):
        raise ValueError(f"{name} must be a list of numbers")
    if any(isinstance(item, bool) for item in value):
        raise ValueError(f"{name} must contain numbers, not booleans")
    return [float(item) for item in value]


def as_float_groups(value: Any, name: str) -> list[list[float]]:
    """Convert a value to a list of lists of floats, raising ValueError on failure.

    Args:
        value: Expected to be a list of lists of numeric values.
        name: Human-readable label used in the error message.

    Returns:
        A ``list[list[float]]`` converted from *value*.

    Raises:
        ValueError: If *value* or any nested element is not a list.
    """
    if not isinstance(value, list):
        raise ValueError(f"{name} must be a list of numeric lists")
    return [
        as_float_list(group, f"{name}[{index}]") for index, group in enumerate(value)
    ]


def normal_cdf(z: float) -> float:
    """Compute the cumulative distribution function of the standard normal distribution.

    Args:
        z: The z-score.

    Returns:
        The probability that a standard normal random variable is less than z.
    """
    return 0.5 * (1 + math.erf(z / math.sqrt(2)))


def validate_survival_sample(
    times: list[float], events: list[int], *, label: str = "data"
) -> None:
    """Validate shared survival lengths, missing values, and event indicators."""
    if len(times) != len(events):
        raise ValueError(f"{label} times and events must have the same length")
    if not times:
        raise ValueError(f"{label} must not be empty")
    if any(not math.isfinite(float(time)) for time in times):
        raise ValueError(f"{label} times must contain finite numeric values")
    if any(time < 0 for time in times):
        raise ValueError(f"{label} times must be non-negative")
    if any(event not in (0, 1) for event in events):
        raise ValueError(f"{label} events must contain only 0 or 1")


def survival_counts(
    times: list[float], events: list[int]
) -> tuple[Counter[float], Counter[float]]:
    """Group events and censorings once, keeping ties in the same risk set."""
    deaths: Counter[float] = Counter()
    censored: Counter[float] = Counter()
    for time, event in zip(times, events):
        counts = deaths if event else censored
        counts[time] += 1
    return deaths, censored


def validate_survival_covariates(
    covariates: list[list[float]], subject_count: int
) -> None:
    if not covariates:
        raise ValueError("at least one covariate is required")
    if any(len(covariate) != subject_count for covariate in covariates):
        raise ValueError("each covariate must match the survival subject count")
    if any(
        not math.isfinite(float(value))
        for covariate in covariates
        for value in covariate
    ):
        raise ValueError("covariates must contain finite numeric values")


def required_str(params: dict[str, Any], key: str) -> str:
    """Extract a required non-empty string parameter.

    Args:
        params: Parameter dictionary.
        key: The key to extract.

    Returns:
        The string value.

    Raises:
        ValueError: If the key is missing or empty.
    """
    value = params.get(key)
    if not isinstance(value, str) or not value.strip():
        raise ValueError(
            f"Parameter '{key}' is required and must be a non-empty string"
        )
    return value
