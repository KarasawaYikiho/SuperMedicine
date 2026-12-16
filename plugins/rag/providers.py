"""Shared RAG contracts plus local and deterministic vector providers."""

from __future__ import annotations

import json
import math
import re
from collections import Counter
from dataclasses import dataclass, field
from datetime import datetime, timezone
from hashlib import sha256
from heapq import nlargest
from pathlib import Path
from typing import Any

from permission.redaction import redact_sensitive
from plugins.rag.storage import atomic_json_write, exclusive_writer


@dataclass(frozen=True)
class RAGProviderConfig:
    """Configuration for local, mock, or external RAG providers.

    Secrets must be referenced by environment variable name via ``api_key_env``
    and read by the concrete provider at runtime.  They must not be hardcoded in
    source files or configuration committed to the repository.
    """

    provider_type: str = "local"
    endpoint: str | None = None
    index_name: str | None = None
    namespace: str | None = None
    api_key_env: str | None = None
    timeout_seconds: float = 10.0
    metadata: dict[str, Any] = field(default_factory=dict)

    def resource_metadata(self) -> dict[str, Any]:
        """Return safe resource metadata without dereferencing secret values."""
        return redact_sensitive(
            {
                "provider_type": self.provider_type,
                "endpoint": self.endpoint,
                "index_name": self.index_name,
                "namespace": self.namespace,
                "api_key_env": self.api_key_env,
                "timeout_seconds": self.timeout_seconds,
                **self.metadata,
            }
        )


class RAGProviderError(Exception):
    """Base class for structured RAG provider errors."""

    code = "rag_error"

    def __init__(
        self,
        message: str,
        *,
        retryable: bool = False,
        details: dict[str, Any] | None = None,
    ):
        super().__init__(message)
        self.message = message
        self.retryable = retryable
        self.details = details or {}

    def to_dict(self) -> dict[str, Any]:
        return {
            "code": self.code,
            "message": redact_sensitive(self.message),
            "retryable": self.retryable,
            "details": redact_sensitive(self.details),
        }


class RAGConfigurationError(RAGProviderError):
    """Provider configuration is incomplete or invalid."""

    code = "configuration_error"


class RAGConnectionError(RAGProviderError):
    """Provider cannot connect to the configured service/index."""

    code = "connection_error"


class RAGQueryTimeoutError(RAGProviderError):
    """Provider query timed out."""

    code = "query_timeout"


class RAGResourceError(RAGProviderError):
    """Provider resource policy, quota, or allocation failed."""

    code = "resource_error"


def make_rag_result(
    items: list[dict[str, Any]] | None = None,
    *,
    provider: str,
    status: str = "success",
    errors: list[dict[str, Any]] | None = None,
    metadata: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Build a stable RAG query result with backward-compatible aliases.

    Canonical result items should include ``id``, ``title`` or ``source``,
    ``score``, and ``snippet`` where those fields are available.  Legacy callers
    can continue to consume ``results``, ``relevance_scores``, and
    ``source_metadata``.
    """

    normalized_items = redact_sensitive(items or [])
    safe_metadata = redact_sensitive(metadata or {})
    return {
        "status": status,
        "provider": provider,
        "items": normalized_items,
        "results": [item.get("snippet", "") for item in normalized_items],
        "relevance_scores": [item.get("score", 0.0) for item in normalized_items],
        "source_metadata": [
            {
                key: value
                for key, value in item.items()
                if key not in {"snippet", "score"}
            }
            for item in normalized_items
        ],
        "errors": redact_sensitive(errors or []),
        "metadata": safe_metadata,
    }


class RAGProvider:
    """RAG Provider 接口"""

    provider_name = "abstract"
    _context: dict[str, Any]

    def connect(self) -> dict[str, Any]:
        """Connect to the backing store if needed and return status metadata."""
        return {"status": "connected", "provider": self.provider_name}

    def store_context(self, key: str, data: Any) -> None:
        """Store transient context for providers without persistent context storage."""
        context = getattr(self, "_context", None)
        if context is None:
            context = self._context = {}
        context[key] = data

    def retrieve_context(self, key: str) -> Any | None:
        """Retrieve transient context for providers without persistent storage."""
        return getattr(self, "_context", {}).get(key)


class EmptyRAGProvider(RAGProvider):
    """空 RAG Provider — 内存存储上下文，无实际检索"""

    provider_name = "empty"

    def query(self, query_text: str, top_k: int = 5) -> dict[str, Any]:
        return make_rag_result(
            [],
            provider=self.provider_name,
            metadata={"query": query_text, "top_k": top_k},
        )


class LocalRAGProvider(RAGProvider):
    """基于本地文件的 RAG Provider"""

    provider_name = "local-bm25"
    _SAFE_CONTEXT_KEY = re.compile(r"^[A-Za-z0-9_.-]+$")

    def __init__(self, storage_dir: Path, *, validate_on_open: bool = True):
        self._storage_dir = Path(storage_dir)
        self._storage_dir.mkdir(parents=True, exist_ok=True)
        self._context_dir = self._storage_dir / "context"
        self._context_dir.mkdir(exist_ok=True)
        self._index_file = self._storage_dir / "documents.json"
        self._lock_file = self._storage_dir / ".documents.lock"
        root = self._storage_dir.resolve()
        if any(path.resolve().parent != root for path in (
            self._context_dir, self._index_file, self._lock_file
        )):
            raise ValueError("Local RAG storage must remain within its index directory")
        # Startup probes validate eagerly. Immediate queries and locked updates
        # validate their own fresh snapshot and need not parse the index twice.
        if validate_on_open:
            self._load_index()

    def _load_index(self) -> list[dict[str, Any]]:
        return self._read_index(self._index_file)

    @staticmethod
    def validate_existing_index(storage_dir: Path) -> None:
        if storage_dir.exists() and not storage_dir.is_dir():
            raise ValueError("Local RAG storage must be a directory")
        index = storage_dir / "documents.json"
        if index.resolve().parent != storage_dir.resolve():
            raise ValueError("Local RAG index must remain inside its storage directory")
        LocalRAGProvider._read_index(index)

    @staticmethod
    def _read_index(index: Path) -> list[dict[str, Any]]:
        try:
            with index.open(encoding="utf-8") as handle:
                documents = json.load(handle)
        except FileNotFoundError:
            return []
        if not isinstance(documents, list) or any(
            not isinstance(doc, dict)
            or not isinstance(doc.get("text"), str)
            or not isinstance(doc.get("metadata", {}), dict)
            or not isinstance(doc.get("tokens"), list)
            or not all(isinstance(token, str) for token in doc["tokens"])
            for doc in documents
        ):
            raise ValueError("Malformed local RAG document index")
        # Legacy BM25 snapshots included terminal punctuation in Latin terms.
        # Normalize them in memory as well as newly tokenized text.
        for doc in documents:
            doc["tokens"] = [token.rstrip(".") for token in doc["tokens"]]
        return documents

    def _record(
        self, document_id: str, chunk_number: int, text: str, metadata: dict[str, Any]
    ) -> dict[str, Any]:
        values = dict(metadata)
        values["document_id"] = document_id
        values.setdefault("chunk_id", f"{document_id}:{chunk_number}")
        values.setdefault("source_type", "local")
        values.setdefault("source_path", "")
        values.setdefault("page", None)
        values.setdefault("section", "")
        values.setdefault("created_at", datetime.now(timezone.utc).isoformat())
        return {
            "id": values["chunk_id"],
            "text": text,
            "metadata": values,
            "tokens": self._tokenize(text),
            "content_hash": sha256(text.encode("utf-8")).hexdigest(),
        }

    def add_document(self, text: str, metadata: dict[str, Any] | None = None) -> None:
        """Deduplicate within a source without losing other sources of the same text."""
        self.add_documents([(text, metadata or {})])

    def add_documents(self, batch: list[tuple[str, dict[str, Any]]]) -> None:
        """Commit one validated batch as a single snapshot under the writer lock."""
        if not batch:
            return
        with exclusive_writer(self._lock_file):
            documents = self._load_index()
            counts: Counter[str] = Counter()
            seen: dict[tuple[str, str], set[str]] = {}
            for doc in documents:
                metadata = doc.get("metadata", {})
                source = str(metadata.get("document_id", ""))
                counts[source] += 1
                seen.setdefault((source, doc["text"]), set()).add(str(metadata.get("chunk_id")))
            original_size = len(documents)
            for text, values in batch:
                source = str(
                    values.get("document_id") or values.get("id") or sha256(text.encode()).hexdigest()
                )
                chunks = seen.setdefault((source, text), set())
                if chunks and ("chunk_id" not in values or str(values["chunk_id"]) in chunks):
                    continue
                record = self._record(source, counts[source], text, values)
                documents.append(record)
                chunks.add(str(record["metadata"]["chunk_id"]))
                counts[source] += 1
            if len(documents) != original_size:
                atomic_json_write(self._index_file, documents)

    def refresh_citation(
        self, document_id: str, *, title: str, doi: str | None, pmid: str | None
    ) -> bool:
        """Synchronize bibliographic edits without re-parsing or re-chunking."""
        with exclusive_writer(self._lock_file):
            documents = self._load_index()
            chunk_ids: set[str] = set()
            changed = False
            count = 0
            expected_counts: set[int] = set()
            for doc in documents:
                metadata = doc.get("metadata", {})
                if metadata.get("document_id") != document_id:
                    continue
                count += 1
                chunk_ids.add(str(metadata.get("chunk_id", "")))
                expected_counts.add(metadata.get("chunk_count", 0))
                for key, value in (("title", title), ("doi", doi), ("pmid", pmid)):
                    if metadata.get(key) != value:
                        metadata[key] = value
                        changed = True
            if changed:
                atomic_json_write(self._index_file, documents)
            # Missing legacy counts trigger a one-time rebuild on reimport.
            # A single surviving chunk cannot stand in for the complete paper.
            return (
                count > 0
                and expected_counts == {count}
                and chunk_ids == {f"{document_id}:{index}" for index in range(count)}
            )

    def remove_document(self, document_id: str) -> int:
        """Remove every chunk belonging to one logical document."""
        return self._replace(document_id, [])

    def replace_document(
        self,
        document_id: str,
        chunks: list[tuple[str, dict[str, Any]]],
    ) -> None:
        """Prepare chunks before acquiring the lock; commit the entire set once."""
        records = [
            self._record(document_id, index, text, metadata)
            for index, (text, metadata) in enumerate(chunks)
        ]
        self._replace(document_id, records)

    def _replace(self, document_id: str, records: list[dict[str, Any]]) -> int:
        with exclusive_writer(self._lock_file):
            documents = self._load_index()
            remaining = [
                doc for doc in documents
                if doc.get("metadata", {}).get("document_id") != document_id
            ]
            removed = len(documents) - len(remaining)
            if records or removed:
                atomic_json_write(self._index_file, remaining + records)
            return removed

    def query(
        self, query: str, top_k: int = 5, scope: str = "literature"
    ) -> dict[str, Any]:
        """查询"""
        if type(top_k) is not int or top_k < 1:
            raise ValueError("top_k must be a positive integer")
        documents = self._load_index()
        if not documents:
            return make_rag_result(
                [],
                provider=self.provider_name,
                metadata={
                    "query": query,
                    "top_k": top_k,
                    "scope": scope,
                    "resource": {"kind": "local_index"},
                },
            )

        # Compute each term's document frequency once per snapshot, not once
        # per document: this keeps lexical ranking linear in the corpus size.
        query_terms = set(self._tokenize(query))
        frequencies: Counter[str] = Counter()
        total_length = 0
        for doc in documents:
            frequencies.update(query_terms.intersection(doc["tokens"]))
            total_length += len(doc["tokens"])
        weights = {
            term: math.log(1 + (len(documents) - count + 0.5) / (count + 0.5))
            for term, count in frequencies.items()
        }
        average_length = total_length / len(documents)
        # Stable ties follow document order. Do not allocate a score tuple or
        # token histogram for documents that cannot contribute a hit.
        scores = (
            (self._bm25_score(weights, doc["tokens"], average_length), doc)
            for doc in documents
            if not query_terms.isdisjoint(doc["tokens"])
        )
        top_results = nlargest(top_k, scores, key=lambda item: item[0]) if weights else []

        items = []
        for score, doc in top_results:
            metadata = doc.get("metadata", {})
            items.append(
                {
                    "id": str(metadata.get("id", doc.get("id", ""))),
                    "title": metadata.get("title")
                    or metadata.get("source")
                    or f"local:{doc.get('id', '')}",
                    "source": metadata.get("source", "local"),
                    "score": round(score, 4),
                    "snippet": doc["text"],
                    "document_id": str(metadata.get("document_id", "")),
                    "chunk_id": str(metadata.get("chunk_id", "")),
                    "content_hash": str(doc.get("content_hash", "")),
                    "source_type": metadata.get("source_type", "local"),
                    "source_path": metadata.get("source_path", ""),
                    "page": metadata.get("page"),
                    "doi": metadata.get("doi"),
                    "pmid": metadata.get("pmid"),
                    "section": metadata.get("section", ""),
                    "created_at": metadata.get("created_at", ""),
                    "metadata": metadata,
                }
            )

        return make_rag_result(
            items,
            provider=self.provider_name,
            metadata={
                "query": query,
                "top_k": top_k,
                "scope": scope,
                "resource": {
                    "kind": "local_index",
                    "document_count": len(documents),
                },
            },
        )

    def store_context(self, key: str, value: Any) -> None:
        """存储项目上下文"""
        context_file = self._context_file_for_key(key)
        atomic_json_write(context_file, value)

    def retrieve_context(self, key: str) -> Any | None:
        """检索项目上下文"""
        context_file = self._context_file_for_key(key)
        if not context_file.exists():
            return None
        with open(context_file, encoding="utf-8") as f:
            return json.load(f)

    def _context_file_for_key(self, key: str) -> Path:
        """Return a context JSON path for a restricted safe key.

        Context keys become filenames under ``self._context_dir``.  Restricting
        them to a conservative filename subset preserves existing safe keys such
        as ``project_1`` while preventing path traversal, absolute paths, drive
        prefixes, and separator tricks from escaping the context directory.
        """
        if not isinstance(key, str) or not key:
            raise ValueError("context key must be a non-empty string")
        if key in {".", ".."} or not self._SAFE_CONTEXT_KEY.fullmatch(key):
            raise ValueError(
                "context key must contain only letters, numbers, underscore, dash, or dot"
            )

        context_root = self._context_dir.resolve()
        context_file = (self._context_dir / f"{key}.json").resolve()
        if context_file.parent != context_root:
            raise ValueError(
                "context key resolves outside the local RAG context directory"
            )
        return context_file

    def _tokenize(self, text: str) -> list[str]:
        """Tokenize Latin medical terms and CJK text without character-only noise."""
        tokens: list[str] = []
        for part in re.findall(r"[a-z0-9][a-z0-9._-]*|[\u3400-\u9fff]+", text.lower()):
            if re.fullmatch(r"[\u3400-\u9fff]+", part):
                tokens.extend(
                    part[index : index + 2]
                    for index in range(max(len(part) - 1, 1))
                )
            else:
                tokens.append(part.rstrip("."))
        return tokens

    @staticmethod
    def _bm25_score(
        weights: dict[str, float], document_tokens: list[str], average_length: float
    ) -> float:
        """Return the BM25 score with precomputed inverse document frequencies."""
        frequencies = Counter(document_tokens)
        k1, b = 1.5, 0.75
        norm = k1 * (1 - b + b * len(document_tokens) / max(average_length, 1.0))
        return sum(
            weight * (frequencies[term] * (k1 + 1)) / (frequencies[term] + norm)
            for term, weight in weights.items()
        )


class MockExternalVectorStoreProvider(RAGProvider):
    """Contract backend that behaves like an external vector index without I/O.

    This provider is intentionally deterministic and dependency-free.  It lets
    callers validate external database/vector-index configuration, connection
    state, timeout/config failures, and stable query result shape without
    requiring a live external service in development or tests.
    """

    provider_name = "mock-external-vector-store"

    def __init__(
        self, config: RAGProviderConfig, records: list[dict[str, Any]] | None = None
    ):
        self.config = config
        self._records = records or []
        self._connected = False

    def connect(self) -> dict[str, Any]:
        try:
            self._validate_config()
        except RAGConfigurationError as exc:
            return {
                "status": "error",
                "provider": self.provider_name,
                "errors": [exc.to_dict()],
                "metadata": {"resource": self.config.resource_metadata()},
            }

        if self.config.endpoint == "mock://connection-error":
            connection_error = RAGConnectionError(
                "Mock vector store connection failed.",
                retryable=True,
                details={
                    "endpoint": self.config.endpoint,
                    "timeout_seconds": self.config.timeout_seconds,
                },
            )
            return {
                "status": "error",
                "provider": self.provider_name,
                "errors": [connection_error.to_dict()],
                "metadata": {"resource": self.config.resource_metadata()},
            }

        if self.config.timeout_seconds > 120:
            resource_error = RAGResourceError(
                "Mock vector store timeout exceeds resource policy.",
                retryable=False,
                details={
                    "timeout_seconds": self.config.timeout_seconds,
                    "max_timeout_seconds": 120,
                },
            )
            return {
                "status": "error",
                "provider": self.provider_name,
                "errors": [resource_error.to_dict()],
                "metadata": {"resource": self.config.resource_metadata()},
            }

        self._connected = True
        return {
            "status": "connected",
            "provider": self.provider_name,
            "metadata": {
                "resource": self.config.resource_metadata(),
                "security": {
                    "external_resource": True,
                    "secret_source": "env" if self.config.api_key_env else "none",
                },
            },
        }

    def query(self, query_text: str, top_k: int = 5) -> dict[str, Any]:
        connection = self.connect() if not self._connected else {"status": "connected"}
        if connection.get("status") != "connected":
            raw_errors = connection.get("errors")
            errors: list[dict[str, Any]] | None = (
                raw_errors if isinstance(raw_errors, list) else None
            )
            return make_rag_result(
                [],
                provider=self.provider_name,
                status="error",
                errors=errors,
                metadata={
                    "query": query_text,
                    "top_k": top_k,
                    "resource": self.config.resource_metadata(),
                },
            )

        if self.config.timeout_seconds <= 0:
            exc = RAGQueryTimeoutError(
                "Mock vector store query timed out.",
                retryable=True,
                details={"timeout_seconds": self.config.timeout_seconds},
            )
            return make_rag_result(
                [],
                provider=self.provider_name,
                status="error",
                errors=[exc.to_dict()],
                metadata={
                    "query": query_text,
                    "top_k": top_k,
                    "resource": self.config.resource_metadata(),
                },
            )

        tokens = set(self._tokenize(query_text))
        ranked: list[dict[str, Any]] = []
        for record in self._records:
            text = str(record.get("text") or record.get("snippet") or "")
            record_tokens = set(self._tokenize(text))
            score = (
                len(tokens & record_tokens) / len(tokens | record_tokens)
                if tokens and record_tokens
                else 0.0
            )
            ranked.append(
                {
                    "id": str(record.get("id", "")),
                    "title": record.get("title")
                    or record.get("source")
                    or str(record.get("id", "")),
                    "source": record.get(
                        "source", self.config.index_name or "external-vector-index"
                    ),
                    "score": round(float(record.get("score", score)), 4),
                    "snippet": text,
                    "metadata": record.get("metadata", {}),
                }
            )

        ranked.sort(key=lambda item: item["score"], reverse=True)
        return make_rag_result(
            ranked[:top_k],
            provider=self.provider_name,
            metadata={
                "query": query_text,
                "top_k": top_k,
                "resource": self.config.resource_metadata(),
                "security": {
                    "external_resource": True,
                    "secret_source": "env" if self.config.api_key_env else "none",
                },
            },
        )

    def _validate_config(self) -> None:
        missing = []
        if not self.config.endpoint:
            missing.append("endpoint")
        if not self.config.index_name:
            missing.append("index_name")
        if missing:
            raise RAGConfigurationError(
                "External vector store configuration is incomplete.",
                details={"missing": missing},
            )

    def _tokenize(self, text: str) -> list[str]:
        return [
            token
            for token in text.lower().replace("/", " ").replace(",", " ").split()
            if token
        ]


__all__ = [
    "RAGProviderConfig",
    "RAGProviderError",
    "RAGConfigurationError",
    "RAGConnectionError",
    "RAGQueryTimeoutError",
    "RAGResourceError",
    "RAGProvider",
    "EmptyRAGProvider",
    "LocalRAGProvider",
    "MockExternalVectorStoreProvider",
    "make_rag_result",
]
