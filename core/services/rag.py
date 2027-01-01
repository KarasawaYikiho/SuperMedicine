"""Local-first retrieval orchestration for generation paths."""

from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path
from tempfile import NamedTemporaryFile
from typing import Any

from core.config_center import DEFAULT_RAG_CONFIG, ConfigCenter
from core.paper_import.reader import PaperPage, PaperQuestion
from core.path_safety import validate_path_in_project_root
from core.runtime_capabilities import RuntimeInvariantError
from core.workspace import WorkspaceManager
from permission.engine import PermissionEngine
from plugins.rag.providers import LocalRAGProvider
from plugins.rag.pubmed_provider import PubmedRAGProvider


@dataclass(frozen=True)
class RAGContext:
    status: str
    sources: tuple[dict[str, Any], ...]
    errors: tuple[dict[str, Any], ...] = ()
    reader_history: tuple[tuple[str, str], ...] | None = None

    def as_prompt_payload(self) -> dict[str, Any]:
        return {
            "status": self.status,
            "sources": list(self.sources),
            "errors": list(self.errors),
        }

    def as_metadata(self) -> dict[str, Any]:
        return {
            "enabled": True,
            "status": self.status,
            "errors": list(self.errors),
        }


class RAGService:
    """Retrieves local evidence without silently falling back to demo content."""

    def __init__(
        self,
        config: ConfigCenter,
        config_path: Path,
        *,
        project_root: str | Path | None = None,
        permission_engine: PermissionEngine | None = None,
        agent_id: str = "alpha",
    ) -> None:
        self._config = config
        self._config_path = Path(config_path)
        self._project_root = (
            Path(project_root).resolve()
            if project_root is not None
            else (
                self._config_path.parent.parent.resolve()
                if self._config_path.parent.name == ".supermedicine"
                else self._config_path.parent.resolve()
            )
        )
        self._permission_engine = permission_engine
        self._agent_id = agent_id
        self._default_storage_dir = self._storage_dir()
        try:
            LocalRAGProvider(self._default_storage_dir)
        except (json.JSONDecodeError, TypeError, ValueError) as exc:
            raise RuntimeInvariantError(
                "rag_index_corrupt",
                "Local RAG index is unavailable; runtime startup was blocked.",
                {"reason": type(exc).__name__},
            ) from exc
        try:
            with NamedTemporaryFile(dir=self._default_storage_dir):
                pass
        except OSError as exc:
            raise RuntimeInvariantError(
                "rag_storage_unavailable",
                "Local RAG storage is not writable; runtime startup was blocked.",
                {"reason": type(exc).__name__},
            ) from exc

    @staticmethod
    def _workspace_index(workspace_path: Path) -> Path:
        return validate_path_in_project_root(
            Path(".supermedicine") / "rag" / "local", workspace_path
        )

    def _storage_dir(self, workspace_path: Path | None = None) -> Path:
        if workspace_path is None:
            return self._config_path.parent / "rag" / "local"
        storage_root = validate_path_in_project_root(
            Path(workspace_path), self._project_root
        )
        return self._workspace_index(storage_root)

    def local_plugin_params(
        self, params: dict[str, Any] | None, workspace_path: Path | None
    ) -> dict[str, Any]:
        """Route explicit local RAG actions to the same index as generation."""
        resolved = dict(params or {})
        resolved.pop("_workspace", None)  # Already resolved against the project root.
        if workspace_path is not None or "storage_dir" not in resolved:
            resolved["storage_dir"] = str(self._storage_dir(workspace_path))
        else:
            resolved["storage_dir"] = str(validate_path_in_project_root(
                resolved["storage_dir"], self._project_root
            ))
        return resolved

    @staticmethod
    def refresh_workspace_citation(
        workspace_path: Path, document_id: str, *, title: str, doi: str | None, pmid: str | None,
        chunk_settings: tuple[int, int] | None = None,
    ) -> bool:
        return LocalRAGProvider(
            RAGService._workspace_index(workspace_path), validate_on_open=False
        ).refresh_citation(document_id, title=title, doi=doi, pmid=pmid, chunk_settings=chunk_settings)

    @staticmethod
    def classify_task(
        task: str, plugin: str | None = None, action: str | None = None
    ) -> str:
        """Classify execution without depending on retrieval keywords."""
        del task
        if action in {"status", "diagnose"} or (action or "").startswith("harness."):
            return "control"
        if plugin in {"medical-writing", "medical-citation"}:
            return "knowledge_generation"
        if plugin is not None:
            return "deterministic_plugin"
        return "knowledge_generation"

    def retrieve(
        self, query: str, workspace_path: Path | None = None, *,
        local_only: bool = False, agent_id: str | None = None,
    ) -> RAGContext:
        try:
            settings = self._config.validated_rag_config()
            top_k = settings["top_k"]
            minimum = settings["min_score"]
            remaining = settings["max_context_chars"]
        except (TypeError, ValueError, OverflowError) as exc:
            raise RuntimeInvariantError(
                "rag_config_invalid", "Invalid retrieval limits; generation was blocked.",
                {"reason": type(exc).__name__},
            ) from exc
        try:
            provider = LocalRAGProvider(self._storage_dir(workspace_path), validate_on_open=False)
            response = provider.query(query, top_k=top_k)
        except (json.JSONDecodeError, OSError, TypeError, ValueError) as exc:
            raise RuntimeInvariantError(
                "rag_index_corrupt",
                "Local RAG index is unavailable; generation was blocked.",
                {"reason": type(exc).__name__},
            ) from exc
        seen: set[tuple[str, str, str]] = set()
        sources: list[dict[str, Any]] = []

        def append_sources(items: list[dict[str, Any]]) -> None:
            nonlocal remaining
            for item in items:
                if not remaining or len(sources) >= top_k:
                    break
                if not isinstance(item, dict) or float(item.get("score", 0.0)) < minimum:
                    continue
                identity = (
                    str(item.get("source", "")),
                    str(item.get("id", "")),
                    str(item.get("content_hash", "")),
                )
                if identity in seen:
                    continue
                snippet = str(item.get("snippet") or "")[:remaining]
                if not snippet.strip():
                    continue
                seen.add(identity)
                remaining -= len(snippet)
                sources.append({**item, "snippet": snippet})

        append_sources(response.get("items", []))
        # Only optional hybrid calls can be elided. Required external checks
        # must still fail closed even when the local ranking fills the budget.
        required = settings["external_fallback"] == "error"
        provider_name = settings["provider"]
        if (
            not local_only and settings["max_context_chars"] and (
                provider_name == "pubmed"
                or (provider_name == "hybrid" and (required or (remaining and len(sources) < top_k)))
            )
        ):
            external = PubmedRAGProvider(
                timeout_seconds=settings["timeout_seconds"],
                permission_engine=self._permission_engine,
                agent_id=self._agent_id if agent_id is None else agent_id,
            ).query(query, top_k=top_k)
            external_items = external.get("items")
            if external.get("status") == "success" and isinstance(external_items, list):
                append_sources(external_items)
            elif required:
                raise RuntimeInvariantError(
                    "rag_external_unavailable",
                    "External retrieval was required but unavailable; generation was blocked.",
                    {"provider": settings["external_provider"]},
                )
            else:
                errors = external.get("errors")
                return RAGContext(
                    "degraded", tuple(sources),
                    tuple(e for e in errors if isinstance(e, dict)) if isinstance(errors, list) else (),
                )
        return RAGContext("used" if sources else "empty", tuple(sources))

    def retrieve_paper(
        self, workspace_path: Path, page: PaperPage, question: PaperQuestion
    ) -> RAGContext:
        """Retrieve a bounded passage anchored to the verified archive page."""
        workspace = WorkspaceManager(self._project_root).get_workspace(page.workspace_id)
        if (
            workspace.path != workspace_path or workspace.metadata.instance_id != page.instance_id
            or page.page != question.page or question.selection not in page.text
        ):
            raise RuntimeInvariantError("rag_page_changed", "Reopen the paper.", {})
        try:
            settings = self._config.validated_rag_config()
            budget = min(settings["max_context_chars"], 12000)
            LocalRAGProvider.validate_existing_index(self._storage_dir(workspace_path))
        except (ValueError, TypeError, OSError, OverflowError) as exc:
            raise RuntimeInvariantError("rag_page_unavailable", "Check retrieval settings and index.", {}) from exc
        if not budget or len(question.selection) > budget or not page.text.strip():
            raise RuntimeInvariantError("rag_page_unavailable", "No eligible passage.", {})
        snippet = question.selection or page.text[:budget]
        if not question.selection and len(page.text) > budget:
            # A matching chunk is an anchor, never a source of additional text.
            ranked = self.retrieve(question.message, workspace_path, local_only=True)
            for hit in ranked.sources:
                if hit.get("document_id") != page.paper_id or (hit.get("page") or 1) != page.page:
                    continue
                anchor = hit["snippet"].replace("\r\n", "\n").replace("\r", "\n")
                position = page.text.find(anchor)
                if position >= 0:
                    start = max(0, min(position - (budget - len(anchor)) // 2, len(page.text) - budget))
                    snippet = page.text[start:start + budget]
                    break
        if not snippet.strip():
            raise RuntimeInvariantError("rag_page_unavailable", "No eligible passage.", {})
        source = {
            "paper_id": page.paper_id,
            "page": page.page,
            "title": page.title,
            "snippet": snippet,
        }
        return RAGContext("used", (source,), reader_history=question.history)

    @staticmethod
    def index_workspace_document(
        workspace_path: Path,
        *,
        text: str,
        document_id: str,
        source_path: Path,
        title: str = "",
        doi: str | None = None,
        pmid: str | None = None,
        page_texts: list[tuple[int, str]] | None = None,
        chunk_size: int = DEFAULT_RAG_CONFIG["chunk_size"],
        chunk_overlap: int = DEFAULT_RAG_CONFIG["chunk_overlap"],
    ) -> None:
        """Replace an extracted document with traceable, bounded chunks."""
        if type(chunk_size) is not int or type(chunk_overlap) is not int or not 0 <= chunk_overlap < chunk_size:
            raise ValueError("rag.chunk_overlap must be nonnegative and smaller than chunk_size")
        provider = LocalRAGProvider(
            RAGService._workspace_index(workspace_path), validate_on_open=False
        )
        chunks: list[tuple[str, dict[str, Any]]] = []
        inputs: list[tuple[int | None, str]] = (
            list(page_texts) if page_texts else [(None, text)]
        )
        for page, page_text in inputs:
            cleaned = page_text.strip()
            if not cleaned:
                continue
            start = 0
            while start < len(cleaned):
                chunk_text = cleaned[start : start + chunk_size]
                chunk_number = len(chunks)
                chunks.append(
                    (
                        chunk_text,
                        {
                            "chunk_id": f"{document_id}:{chunk_number}",
                            "chunk_size": chunk_size,
                            "chunk_overlap": chunk_overlap,
                            "title": title or source_path.name,
                            "source": "paper_import",
                            "doi": doi,
                            "pmid": pmid,
                            "source_path": source_path.name,
                            "source_type": "paper",
                            "page": page,
                            "section": "",
                        },
                    )
                )
                if start + chunk_size >= len(cleaned):
                    break
                start += chunk_size - chunk_overlap
        if not chunks:
            raise ValueError("Cannot index a document without extractable text")
        for _, metadata in chunks:
            metadata["chunk_count"] = len(chunks)
        provider.replace_document(document_id, chunks)

    @staticmethod
    def remove_workspace_document(workspace_path: Path, document_id: str) -> int:
        """Remove all RAG chunks associated with one imported paper."""
        return LocalRAGProvider(
            RAGService._workspace_index(workspace_path), validate_on_open=False
        ).remove_document(document_id)
