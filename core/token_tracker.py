"""Token usage tracker with JSONL persistence."""

from __future__ import annotations

import json
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path
from typing import Literal

from core.time_utils import utc_now


@dataclass
class TokenRecord:
    """A single token usage record."""

    timestamp: str
    provider: str
    model: str
    prompt_tokens: int
    completion_tokens: int
    total_tokens: int


class TokenTracker:
    """Track and persist LLM token usage in JSONL format."""

    def __init__(self, path: Path) -> None:
        self._path = path

    def record(
        self,
        provider: str,
        model: str,
        *,
        prompt_tokens: int,
        completion_tokens: int,
    ) -> None:
        """Append a new token usage record."""
        if any(type(n) is not int or n < 0 for n in (prompt_tokens, completion_tokens)):
            raise ValueError("Token counts must be nonnegative integers")
        rec = TokenRecord(
            timestamp=utc_now(),
            provider=provider,
            model=model,
            prompt_tokens=prompt_tokens,
            completion_tokens=completion_tokens,
            total_tokens=prompt_tokens + completion_tokens,
        )
        self._append_to_file(rec)

    def summary(self) -> dict[str, int]:
        """Aggregate on demand; creating an LLM client never reads history."""
        return self._aggregate(None)[""]

    def summary_by_provider(self) -> dict[str, dict[str, int]]:
        """Return usage grouped by provider."""
        return self._aggregate("provider")

    def summary_by_model(self) -> dict[str, dict[str, int]]:
        """Return usage grouped by model."""
        return self._aggregate("model")

    @staticmethod
    def _empty_totals() -> dict[str, int]:
        return {
            "total_prompt_tokens": 0,
            "total_completion_tokens": 0,
            "total_tokens": 0,
            "request_count": 0,
        }

    def _aggregate(
        self, field: Literal["provider", "model"] | None
    ) -> dict[str, dict[str, int]]:
        groups = {"": self._empty_totals()} if field is None else {}
        for record in self._iter_records():
            key = getattr(record, field) if field else ""
            if key not in groups:
                groups[key] = self._empty_totals()
            totals = groups[key]
            totals["total_prompt_tokens"] += record.prompt_tokens
            totals["total_completion_tokens"] += record.completion_tokens
            totals["total_tokens"] += record.prompt_tokens + record.completion_tokens
            totals["request_count"] += 1
        return groups

    def _iter_records(self) -> Iterator[TokenRecord]:
        try:
            stream = self._path.open(encoding="utf-8")
        except FileNotFoundError:
            return
        with stream:
            for line in stream:
                if line.strip():
                    yield TokenRecord(**json.loads(line))

    def _append_to_file(self, record: TokenRecord) -> None:
        """Append a single record to the JSONL file."""
        self._path.parent.mkdir(parents=True, exist_ok=True)
        with self._path.open("a", encoding="utf-8") as f:
            f.write(json.dumps(vars(record), ensure_ascii=False, separators=(",", ":")) + "\n")
