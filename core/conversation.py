"""Short-lived conversation snapshots shared by the Python chat surfaces."""

from __future__ import annotations

import json
from collections import OrderedDict
from collections.abc import Callable
from dataclasses import asdict, dataclass, field, replace
from hashlib import sha256
from pathlib import Path
from secrets import token_urlsafe
from threading import Lock
from time import monotonic
from typing import Any

from core.config_center import ConfigCenter
from core.llm_output import visible_text
from core.llm_providers.config import LLMProviderConfig
from core.workspace import WorkspaceManager

LIFETIME_SECONDS = 2 * 60 * 60


def active_model(config: ConfigCenter) -> LLMProviderConfig:
    """Resolve the same startup provider and environment values as the client."""
    last = config.get_llm_last_provider_name().strip().lower()
    name = last if last and last in config.get_llm_providers() else config.get_llm_runtime_provider_name()
    return LLMProviderConfig.from_mapping(name, config.get_llm_provider_config(name))


def _fingerprint(model: LLMProviderConfig) -> str:
    return sha256(json.dumps(asdict(model), sort_keys=True).encode()).hexdigest()


def model_revision(config: ConfigCenter) -> str:
    return _fingerprint(active_model(config))


@dataclass(frozen=True, slots=True)
class ContextScope:
    revision: str
    workspace_id: str = ""
    instance: str = ""
    paper_id: str = ""
    imported_at: str = ""
    updated_at: str = ""

    def verify(self, config_path: Path, root: Path, client: Any) -> None:
        """Recheck just before sending history, including a queued model change."""
        fresh = ConfigCenter(config_path)
        actual = getattr(client, "config", None)
        configured = active_model(fresh)
        if fresh.load_error or _fingerprint(configured) != self.revision or (
            isinstance(actual, LLMProviderConfig) and any(
                getattr(actual, key) != getattr(configured, key)
                for key in ("provider", "base_url", "model", "api_key")
            )
        ):
            raise ValueError("Model configuration changed")
        if self.workspace_id:
            manager = WorkspaceManager(root)
            if manager.load_metadata(self.workspace_id).instance_id != self.instance:
                raise ValueError("Workspace changed")
            if self.paper_id:
                from core.paper_import import PaperImporter

                paper = PaperImporter(manager, config_path=config_path).get_paper(self.workspace_id, self.paper_id)
                imported = paper.imported_at.isoformat() if paper.imported_at else ""
                updated = paper.updated_at.isoformat() if paper.updated_at else ""
                if paper.id != self.paper_id or imported != self.imported_at or updated != self.updated_at:
                    raise ValueError("Paper changed")


def estimate_tokens(text: str) -> int:
    """Count each Unicode scalar or run of up to four ASCII characters."""
    total = run = 0
    for char in text:
        if char.isascii():
            total += int(run == 0)
            run = (run + 1) % 4
        else:
            run = 0
            total += 1
    return total


def _clip(text: str, limit: int) -> str:
    if limit < 1:
        return ""
    if len(text) <= limit or estimate_tokens(text[:4 * limit + 1]) <= limit:
        return text
    left, right = 0, min(4 * (limit - 1), len(text))
    while left < right:
        size = (left + right + 1) // 2
        if estimate_tokens(text[:size]) < limit:
            left = size
        else:
            right = size - 1
    return text[:left].rstrip() + "…"


@dataclass(frozen=True, slots=True)
class Turn:
    question: str
    answer: str

    @property
    def cost(self) -> int:
        return 8 + estimate_tokens(self.question) + estimate_tokens(self.answer)


class ContextView(dict[str, Any]):
    """Projection issued by the local store, never by a provider or plugin."""


@dataclass(frozen=True, slots=True)
class ContextState:
    scope: ContextScope
    lineage: str = field(default_factory=lambda: token_urlsafe(24))
    recent: tuple[Turn, ...] = field(default=(), repr=False)
    compacted: int = 0
    summary: str = field(default="", repr=False)
    method: str = "none"
    expires: float = field(default_factory=lambda: monotonic() + LIFETIME_SECONDS, compare=False)

    @property
    def used(self) -> int:
        return sum(turn.cost for turn in self.recent) + (
            estimate_tokens(self.summary) + 4 if self.summary else 0
        )

    def append(self, question: str, answer: str) -> ContextState:
        # A single oversized reply can close the window even with auto disabled.
        turn = Turn(_clip(question, 8192), _clip(visible_text(answer), 8192))
        return replace(self, recent=(*self.recent, turn))

    def for_prompt(self, budget: int) -> ContextState:
        """Temporarily fit a smaller budget without committing or billing for a summary."""
        if self.used < budget:
            return self
        if not self.recent:
            return replace(self, summary=_clip(self.summary, budget // 4))
        return self.compact(budget)

    def payload(self) -> str:
        return json.dumps({
            "prior_summary": self.summary,
            "prior_turns": [asdict(turn) for turn in self.recent],
        }, ensure_ascii=False, separators=(",", ":"))

    def compact(
        self, budget: int, summarize: Callable[[ContextState, int], str] | None = None,
    ) -> ContextState:
        if not self.recent:
            return self
        keep = 0
        remaining = budget // 2
        for turn in reversed(self.recent[1:]):
            if keep == 2 or turn.cost > remaining:
                break
            remaining -= turn.cost
            keep += 1
        cut = len(self.recent) - keep
        early = replace(self, recent=self.recent[:cut])
        limit = min(1024, budget // 4)
        summary = ""
        if summarize is not None:
            try:
                summary = _clip(visible_text(summarize(early, limit)).strip(), limit)
            except Exception:  # noqa: BLE001
                # Never log provider exceptions that could echo the request.
                summary = ""
        method = "model" if summary else "local"
        if not summary:
            summary = early._extract(limit)
        return replace(
            self, summary=summary, recent=self.recent[cut:],
            compacted=self.compacted + cut, method=method,
        )

    def _extract(self, limit: int) -> str:
        # Preserve earlier goals and the most recent exchanges even when the
        # old summary or first answer consumes the entire available window.
        parts = [_clip(self.summary, limit // 3)] if self.summary else []
        turns = self.recent if len(self.recent) <= 4 else (self.recent[0], *self.recent[-3:])
        room = (limit - sum(estimate_tokens(p) + 1 for p in parts)) // len(turns) - 6
        for turn in turns:
            question = _clip(turn.question, room // 2)
            answer = _clip(turn.answer, room - estimate_tokens(question))
            parts.append(f"问：{question}\n答：{answer}")
        return _clip("\n".join(parts), limit)


@dataclass(frozen=True, slots=True)
class PromptHistory:
    """A transient, revocable grant. This object is never saved or serialized."""

    state: ContextState
    current: Callable[[], bool]

    def verify(self, config_path: Path, root: Path, client: Any) -> None:
        self.state.scope.verify(config_path, root, client)
        if not self.current():
            raise ValueError("Expired conversation")


class ContextStore:
    """Bounded immutable branches. A cleared or evicted parent cannot be revived."""

    def __init__(self, capacity: int = 128) -> None:
        self._states: OrderedDict[str, ContextState] = OrderedDict()
        self._capacity = capacity
        self._lock = Lock()

    def export(self, cursor: str) -> ContextState | None:
        with self._lock:
            self._expire()
            state = self._states.get(cursor)
            if state is not None:
                self._states.move_to_end(cursor)
            return state

    def _expire(self) -> None:
        now = monotonic()
        for key in [k for k, state in self._states.items() if state.expires <= now]:
            del self._states[key]

    def _put(self, cursor: str, state: ContextState) -> None:
        self._states[cursor] = state
        self._states.move_to_end(cursor)
        while len(self._states) > self._capacity:
            self._states.popitem(last=False)

    def restore(self, cursor: str, state: ContextState) -> None:
        """Restore trusted parent-process state in an isolated terminal worker."""
        with self._lock:
            if state.expires > monotonic():
                self._put(cursor, state)

    def save(self, state: ContextState, budget: int, parent: str) -> ContextView | None:
        cursor = token_urlsafe(32)
        with self._lock:
            self._expire()
            if parent and (parent not in self._states or self._states[parent].lineage != state.lineage):
                return None
            self._put(cursor, replace(state, expires=monotonic() + LIFETIME_SECONDS))
        return ContextView(
            cursor=cursor, budget=budget, used=state.used, turns=state.compacted + len(state.recent),
            retained=len(state.recent), compacted=state.compacted,
            method=state.method, summary=state.summary,
        )

    def clear(self, lineage: str | None = None) -> None:
        with self._lock:
            if lineage is None:
                self._states.clear()
            else:
                for key, state in list(self._states.items()):
                    if state.lineage == lineage:
                        del self._states[key]
