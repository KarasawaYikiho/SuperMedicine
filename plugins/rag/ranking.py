"""Snapshot-scoped BM25. SQLite holds only disposable in-memory postings."""

from __future__ import annotations

import heapq
import json
import math
import sqlite3
import weakref
from collections import Counter
from functools import lru_cache
from pathlib import Path
from threading import Lock
from typing import Any

from plugins.rag.storage import read_snapshot_bytes


def decode_documents(raw: bytes) -> list[dict[str, Any]]:
    documents = json.loads(raw.decode("utf-8"))
    if not isinstance(documents, list):
        raise ValueError("Malformed local RAG document index")
    for doc in documents:
        if (
            not isinstance(doc, dict)
            or not isinstance(doc.get("text"), str)
            or not isinstance(doc.get("metadata", {}), dict)
            or not isinstance(doc.get("tokens"), list)
        ):
            raise ValueError("Malformed local RAG document index")
        # Legacy snapshots included terminal punctuation in Latin tokens.
        try:
            doc["tokens"] = [token.rstrip(".") for token in doc["tokens"]]
        except AttributeError as exc:
            raise ValueError("Malformed local RAG document index") from exc
    return documents


class SearchSnapshot:
    """Read-only document payload; serialize the small per-query SQL scratch table."""

    def __init__(self, raw: bytes, *, reusable: bool = True):
        self.documents = decode_documents(raw)
        self._reusable = reusable
        self._first_query = True
        self._lock = Lock()
        self._db: sqlite3.Connection | None = None
        self._weights: dict[str, float] = {}
        self._last: tuple[frozenset[str], int, list[tuple[float, dict[str, Any]]]] | None = None

    def _scan(self, terms: set[str], limit: int) -> list[tuple[float, dict[str, Any]]]:
        """One-shot CLI lookups should not pay to index unrelated words."""
        count = len(self.documents)
        average = max(sum(len(d["tokens"]) for d in self.documents) / count, 1.0)
        postings: dict[str, list[tuple[int, int]]] = {}
        for index, doc in enumerate(self.documents):
            tokens = doc["tokens"]
            if terms.isdisjoint(tokens):
                continue
            if len(terms) <= 3:
                # Small queries dominate one-shot CLI lookups. list.count
                # avoids a Python callback for every token in a matching chunk.
                for term in terms:
                    tf = tokens.count(term)
                    if tf:
                        postings.setdefault(term, []).append((index, tf))
            else:
                for token, tf in Counter(t for t in tokens if t in terms).items():
                    postings.setdefault(token, []).append((index, tf))
        scores: dict[int, float] = {}
        for term in sorted(postings):
            entries = postings[term]
            weight = math.log(1 + (count - len(entries) + 0.5) / (len(entries) + 0.5))
            for index, tf in entries:
                norm = 1.5 * (0.25 + 0.75 * len(self.documents[index]["tokens"]) / average)
                scores[index] = scores.get(index, 0.0) + weight * (tf * 2.5) / (tf + norm)
        best = heapq.nsmallest(limit, scores, key=lambda i: (-scores[i], i))
        return [(scores[index], self.documents[index]) for index in best]

    def _build(self) -> sqlite3.Connection:
        count = len(self.documents)
        average = max(sum(len(d["tokens"]) for d in self.documents) / count, 1.0)
        frequencies: Counter[str] = Counter()
        db = sqlite3.connect(":memory:", check_same_thread=False)
        try:
            db.execute("PRAGMA temp_store = MEMORY")
            db.execute("CREATE TABLE postings(term TEXT, doc INTEGER, tf INTEGER, norm REAL)")
            db.execute("CREATE TABLE query_terms(term TEXT PRIMARY KEY, weight REAL) WITHOUT ROWID")
            with db:
                for index, doc in enumerate(self.documents):
                    counts = Counter(doc["tokens"])
                    frequencies.update(counts.keys())
                    norm = 1.5 * (0.25 + 0.75 * len(doc["tokens"]) / average)
                    db.executemany(
                        "INSERT INTO postings VALUES(?, ?, ?, ?)",
                        ((term, index, tf, norm) for term, tf in counts.items()),
                    )
                db.execute("CREATE INDEX by_term ON postings(term)")
            self._weights = {
                term: math.log(1 + (count - df + 0.5) / (df + 0.5))
                for term, df in frequencies.items()
            }
        except BaseException:
            db.close()
            raise
        # No reader can observe the temporary builder state. Do not retain
        # expanded token arrays in addition to the searchable representation.
        for doc in self.documents:
            del doc["tokens"]
        weakref.finalize(self, db.close)
        return db

    def rank(self, terms: set[str], limit: int) -> list[tuple[float, dict[str, Any]]]:
        if not terms or not self.documents:
            return []
        limit = min(limit, len(self.documents))
        with self._lock:
            if self._last is not None and self._last[0] == terms and limit <= self._last[1]:
                return self._last[2][:limit]
            try:
                if self._first_query or not self._reusable:
                    self._first_query = False
                    ranked = self._scan(terms, limit)
                    if self._reusable and len(terms) <= 128 and limit <= 128:
                        self._last = (frozenset(terms), limit, ranked.copy())
                    return ranked
                if self._db is None:
                    self._db = self._build()
                db = self._db
                with db:
                    db.execute("DELETE FROM query_terms")
                    db.executemany(
                        "INSERT INTO query_terms VALUES(?, ?)",
                        ((term, self._weights[term]) for term in sorted(terms) if term in self._weights),
                    )
                    # Drive the join from the small term set, not the corpus.
                    # No SQL variable-count limit on long user questions.
                    rows = db.execute(
                        """SELECT p.doc, SUM(q.weight * (p.tf * 2.5) / (p.tf + p.norm)) AS score
                           FROM query_terms q CROSS JOIN postings p ON p.term = q.term
                           GROUP BY p.doc ORDER BY score DESC, p.doc ASC LIMIT ?""",
                        (limit,),
                    ).fetchall()
            except (sqlite3.Error, UnicodeError) as exc:
                raise ValueError("Local RAG ranking failed") from exc
            ranked = [(score, self.documents[index]) for index, score in rows]
            if len(terms) <= 128 and limit <= 128:
                self._last = (frozenset(terms), limit, ranked.copy())
            return ranked


class _IndexSlot:
    """One validated snapshot per workspace; compare bytes without hashing the corpus."""

    def __init__(self) -> None:
        self._lock = Lock()
        self._current: tuple[bytes, SearchSnapshot] | None = None

    def load(self, raw: bytes) -> SearchSnapshot:
        with self._lock:
            if self._current is None or raw != self._current[0]:
                self._current = (raw, SearchSnapshot(raw))
            return self._current[1]


@lru_cache(maxsize=2)
def _slot(path: Path) -> _IndexSlot:
    return _IndexSlot()


def search_snapshot(index: Path) -> SearchSnapshot:
    try:
        raw = read_snapshot_bytes(index)
    except FileNotFoundError:
        raw = b"[]"
    if len(raw) > 16 * 1024 * 1024:
        return SearchSnapshot(raw, reusable=False)
    return _slot(index.resolve()).load(raw)
