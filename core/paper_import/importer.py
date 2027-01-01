"""Copy-only, workspace-contained paper importer core."""

from __future__ import annotations

import hashlib
import json
import re
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from io import BytesIO
from dataclasses import dataclass, replace
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

from core.config_center import ConfigCenter, resolve_config_path
from core.paper_import.contracts import (
    MissingPaperSourceError,
    SUPPORTED_PAPER_EXTENSIONS,
    PaperImportResult,
    PaperMetadata,
    PaperMetadataError,
    UnsupportedPaperFormatError,
)
from core.path_safety import validate_path_in_project_root
from core.paper_import.reader import (
    PaperMatches, PaperPage, StaleWorkspaceError, find_text, legacy_pages, page_text, readable_text,
)
from core.secure_files import read_snapshot
from core.serialization import json_ready
from core.time_utils import utc_now_datetime
from core.workspace import WorkspaceInfo, WorkspaceManager
from plugins.rag.storage import atomic_json_write, atomic_write, exclusive_writer


_EDITABLE_METADATA_FIELDS: tuple[str, ...] = (
    "title",
    "authors",
    "doi",
    "pmid",
    "notes",
    "tags",
)


@dataclass(frozen=True)
class _ImportPaths:
    stored: Path
    metadata: Path
    metadata_dir: Path
    log: Path


def _metadata_value(metadata: PaperMetadata | dict[str, Any] | None, field: str) -> Any:
    if metadata is None:
        return None
    if isinstance(metadata, dict):
        return metadata.get(field)
    return getattr(metadata, field, None)


def _parse_datetime(value: Any) -> datetime | None:
    if value is None or isinstance(value, datetime):
        return value
    if isinstance(value, str):
        return datetime.fromisoformat(value)
    return None


def _normalize_doi(value: Any) -> str | None:
    if not isinstance(value, str):
        return None
    normalized = value.strip().lower()
    for prefix in ("https://doi.org/", "http://doi.org/", "doi:"):
        if normalized.startswith(prefix):
            normalized = normalized.removeprefix(prefix).strip()
    return normalized or None


def _normalize_pmid(value: Any) -> str | None:
    if not isinstance(value, str):
        return None
    normalized = value.strip()
    normalized = re.sub(r"^pmid\s*:\s*", "", normalized, flags=re.IGNORECASE).strip()
    if normalized.isdigit():
        return normalized
    digits = "".join(character for character in normalized if character.isdigit())
    return digits or None


class PaperImporter:
    """Import local paper files by copying bytes into an existing workspace."""

    def __init__(
        self, project_root: str | Path | WorkspaceManager | None = None,
        *, config_path: str | Path | None = None,
    ) -> None:
        if isinstance(project_root, WorkspaceManager):
            self.workspace_manager = project_root
        else:
            self.workspace_manager = WorkspaceManager(project_root)
        self.project_root = self.workspace_manager.project_root
        self.config_path = Path(config_path) if config_path else resolve_config_path(self.project_root)

    def import_file(
        self,
        workspace_id: str,
        source_path: str | Path,
        metadata: PaperMetadata | dict[str, Any] | None = None,
    ) -> PaperImportResult:
        """Copy *source_path* into *workspace_id* and persist metadata/log records."""

        source, extension, source_bytes, sha256 = self._read_source(source_path)
        workspace = self.workspace_manager.get_workspace(workspace_id)
        paths = self._prepare_import_paths(workspace, sha256, extension)
        with exclusive_writer(paths.log.with_suffix(".lock")):
            now = utc_now_datetime()
            duplicate = self._duplicate_result(
                workspace, paths, source, source_bytes, sha256, now, metadata
            )
            if duplicate is not None:
                return duplicate
            return self._store_new_paper(
                workspace, paths, source, extension, source_bytes, sha256, now, metadata
            )

    @staticmethod
    def _read_source(source_path: str | Path) -> tuple[Path, str, bytes, str]:
        source = Path(source_path).expanduser()
        if not source.exists() or not source.is_file():
            raise MissingPaperSourceError(
                f"Paper source must exist and be a file: {source}"
            )
        extension = source.suffix.lower()
        if extension not in SUPPORTED_PAPER_EXTENSIONS:
            raise UnsupportedPaperFormatError(
                f"Unsupported paper format: {extension or '<none>'}"
            )
        source_bytes = source.read_bytes()
        return source, extension, source_bytes, hashlib.sha256(source_bytes).hexdigest()

    def _prepare_import_paths(
        self, workspace: WorkspaceInfo, sha256: str, extension: str
    ) -> _ImportPaths:
        originals = self._workspace_child(workspace, "papers", "originals")
        metadata = self._workspace_child(workspace, "papers", "metadata")
        imports = self._workspace_child(workspace, "papers", "imports")
        for directory in (originals, metadata, imports):
            directory.mkdir(parents=True, exist_ok=True)
        return _ImportPaths(
            stored=self._workspace_child(
                workspace, "papers", "originals", f"{sha256}{extension}"
            ),
            metadata=self._workspace_child(
                workspace, "papers", "metadata", f"{sha256}.json"
            ),
            metadata_dir=metadata,
            log=self._workspace_child(
                workspace, "papers", "imports", "import-log.jsonl"
            ),
        )

    def _duplicate_result(
        self,
        workspace: WorkspaceInfo,
        paths: _ImportPaths,
        source: Path,
        source_bytes: bytes,
        sha256: str,
        now: datetime,
        metadata: PaperMetadata | dict[str, Any] | None,
    ) -> PaperImportResult | None:
        duplicate = None
        if paths.metadata.exists():
            duplicate = (
                paths.metadata,
                self._load_metadata(paths.metadata),
                "sha256_already_imported",
            )
        if duplicate is None:
            duplicate = self._find_metadata_duplicate(paths.metadata_dir, metadata)
        if duplicate is None:
            return None
        metadata_path, existing, reason = duplicate
        # Keep curated metadata and never index a DOI/PMID duplicate's bytes
        # under the original paper's identity. Retry only from the stored copy.
        stored = self._original(workspace, existing)
        verified: bytes | None = None
        if not stored.exists() and sha256 == existing.sha256:
            # Repair a lost archive only from a byte-identical input. A DOI/PMID
            # match alone is not proof of identity and must not overwrite a copy.
            atomic_write(stored, source_bytes)
            verified = source_bytes
        else:
            try:
                archived = stored.read_bytes()
                if hashlib.sha256(archived).hexdigest() == existing.sha256:
                    verified = archived
            except OSError:
                pass
        if verified is None:
            from core.services.rag import RAGService

            RAGService.remove_workspace_document(workspace.path, str(existing.id))
            status = "imported_with_index_error"
            warnings = ["rag_index_failed: original missing or changed; restore the original paper"]
        else:
            status, warnings = self._index_paper(workspace, existing, source_bytes=verified, refresh=True)
        self._log_duplicate_import(
            index_status=status,
            import_log_path=paths.log,
            imported_at=now,
            paper_id=existing.id,
            sha256=sha256,
            source_path=source,
            stored_path=existing.stored_path,
            metadata_path=metadata_path,
            duplicate_reason=reason,
        )
        return PaperImportResult(
            metadata=existing,
            status=status,
            warnings=warnings,
            source_path=source,
            duplicate=True,
            duplicate_reason=reason,
        )

    def _store_new_paper(
        self,
        workspace: WorkspaceInfo,
        paths: _ImportPaths,
        source: Path,
        extension: str,
        source_bytes: bytes,
        sha256: str,
        now: datetime,
        metadata: PaperMetadata | dict[str, Any] | None,
    ) -> PaperImportResult:
        paper = PaperMetadata(
            id=sha256,
            sha256=sha256,
            stored_path=paths.stored,
            format=extension,
            imported_at=now,
            updated_at=now,
        )
        self._apply_editable_metadata(paper, metadata)
        atomic_write(paths.stored, source_bytes)
        self._write_metadata(paths.metadata, paper)
        import_status, import_warnings = self._index_paper(
            workspace, paper, source_bytes=source_bytes
        )
        if paper.pages is not None:
            self._write_metadata(paths.metadata, paper)
        log_record = {
            "event": "paper_imported",
            "imported_at": now,
            "paper_id": paper.id,
            "sha256": sha256,
            "source_path": source,
            "stored_path": paths.stored,
            "metadata_path": paths.metadata,
            "index_status": import_status,
        }
        with paths.log.open("a", encoding="utf-8") as log_file:
            log_file.write(
                json.dumps(json_ready(log_record), ensure_ascii=False, sort_keys=True)
                + "\n"
            )
        return PaperImportResult(
            metadata=paper,
            source_path=source,
            status=import_status,
            warnings=import_warnings,
        )

    def _original(self, workspace: WorkspaceInfo, paper: PaperMetadata) -> Path:
        """Only use a content-addressed original in this workspace, never a saved arbitrary path."""
        if (
            not paper.id or not re.fullmatch(r"[a-f0-9]{64}", paper.id)
            or paper.sha256 != paper.id or paper.format not in SUPPORTED_PAPER_EXTENSIONS
        ):
            raise MissingPaperSourceError("Invalid stored paper identity")
        original = self._workspace_child(
            workspace, "papers", "originals", f"{paper.id}{paper.format}"
        )
        expected = workspace.path / "papers" / "originals" / f"{paper.id}{paper.format}"
        if original != expected.absolute():
            raise MissingPaperSourceError("Invalid stored paper location")
        return original

    def _refresh_citation(
        self, workspace: WorkspaceInfo, paper: PaperMetadata,
        chunk_settings: tuple[int, int] | None = None,
    ) -> bool:
        from core.services.rag import RAGService

        if paper.format not in {".txt", ".md", ".pdf"}:
            return False
        stored = self._original(workspace, paper)
        return RAGService.refresh_workspace_citation(
            workspace.path, str(paper.id), title=paper.title or stored.name,
            doi=paper.doi, pmid=paper.pmid, chunk_settings=chunk_settings,
        )

    def _index_paper(
        self, workspace: WorkspaceInfo, paper: PaperMetadata, *, source_bytes: bytes, refresh: bool = False
    ) -> tuple[str, list[str]]:
        """A copy can succeed without indexing; never report empty text as indexed."""
        from core.services.rag import RAGService

        if paper.format not in {".txt", ".md", ".pdf"}:
            return "not_indexed", []
        try:
            stored = self._original(workspace, paper)
            document_id = str(paper.id)
            config = ConfigCenter(self.config_path)
            if config.load_error:
                raise ValueError("Cannot read indexing settings")
            settings = config.validated_rag_config()
            if refresh and self._refresh_citation(
                workspace, paper, (settings["chunk_size"], settings["chunk_overlap"])
            ):
                return "imported", []
            page_texts = None
            warnings: list[str] = []
            if paper.format == ".pdf":
                from pypdf import PdfReader

                reader = PdfReader(BytesIO(source_bytes))
                paper.pages = len(reader.pages)
                page_texts = [
                    (number, page.extract_text() or "")
                    for number, page in enumerate(reader.pages, start=1)
                ]
                text = ""
                empty_pages = [number for number, body in page_texts if not body.strip()]
                if len(empty_pages) == len(page_texts):
                    return "ocr_required", ["ocr_required: PDF contains no extractable text"]
                if empty_pages:
                    warnings.append(f"partial_text: {len(empty_pages)} PDF page(s) had no extractable text")
            else:
                text = readable_text(source_bytes)
                paper.pages = int(bool(text.strip()))
                if not text.strip():
                    if source_bytes.strip():
                        return "not_indexed", []
                    return "imported_with_index_error", ["rag_index_failed: document contains no text"]
            RAGService.index_workspace_document(
                workspace.path,
                text=text,
                document_id=document_id,
                source_path=stored,
                title=paper.title,
                doi=paper.doi,
                pmid=paper.pmid,
                page_texts=page_texts,
                chunk_size=settings["chunk_size"],
                chunk_overlap=settings["chunk_overlap"],
            )
            return "imported", warnings
        except Exception:
            # PDF parsers may raise different exception families. Keep the copy
            # available for retry without leaking file paths or document text.
            return "imported_with_index_error", ["rag_index_failed: retry paper indexing"]

    import_paper = import_file

    def page_count(self, workspace_id: str, paper: PaperMetadata) -> int:
        if paper.format not in {".pdf", ".md", ".txt"}:
            return int(paper.format in SUPPORTED_PAPER_EXTENSIONS)
        if type(paper.pages) is int and paper.pages >= 0:
            return paper.pages
        try:
            original = self._original(self.workspace_manager.get_workspace(workspace_id), paper)
            info = original.stat()
            return legacy_pages(original, str(paper.id), info.st_mtime_ns, info.st_size)
        except (OSError, ValueError, MissingPaperSourceError, UnsupportedPaperFormatError):
            return 0

    @contextmanager
    def _reader_source(
        self, workspace_id: str, paper_id: str, instance: str | None,
    ) -> Iterator[tuple[Path, PaperMetadata, str]]:
        workspace = self.workspace_manager.get_workspace(workspace_id)
        if instance is not None and instance != workspace.metadata.instance_id:
            raise StaleWorkspaceError("工作区已更换，请重新打开论文。")
        if workspace.path != self.workspace_manager.workspace_anchor(workspace_id):
            raise MissingPaperSourceError("工作区位置无效。")
        paper = self.get_paper(workspace_id, paper_id)
        if paper.id != paper_id:
            raise MissingPaperSourceError("论文标识无效。")
        current = workspace.metadata.instance_id
        yield self._original(workspace, paper), paper, current
        if self.workspace_manager.load_metadata(workspace_id).instance_id != current:
            raise StaleWorkspaceError("工作区已更换，请重新打开论文。")

    def read_page(
        self, workspace_id: str, paper_id: str, page: int, *, instance: str | None = None
    ) -> PaperPage:
        with self._reader_source(workspace_id, paper_id, instance) as (original, paper, current):
            text, pages = page_text(original, paper_id, page)
            return PaperPage(
                workspace_id, current, paper_id, paper.title or "未命名论文", page, pages, text,
            )

    def find_in_paper(
        self, workspace_id: str, paper_id: str, query: str, *, instance: str,
        cancelled: Callable[[], bool] | None = None,
    ) -> PaperMatches:
        with self._reader_source(workspace_id, paper_id, instance) as (original, _, _):
            return find_text(original, paper_id, query, cancelled)

    def list_papers(self, workspace_id: str) -> list[PaperMetadata]:
        """Return all persisted paper metadata for an existing workspace."""

        workspace = self.workspace_manager.get_workspace(workspace_id)
        metadata_dir = self._workspace_child(workspace, "papers", "metadata")
        if not metadata_dir.exists():
            return []
        return [
            self._load_metadata(path) for path in sorted(metadata_dir.glob("*.json"))
        ]

    def get_paper(self, workspace_id: str, paper_id: str) -> PaperMetadata:
        """Return one paper metadata record from an existing workspace."""

        path = self._metadata_path_for_paper(workspace_id, paper_id)
        if not path.exists() or not path.is_file():
            raise MissingPaperSourceError(f"Paper metadata not found: {paper_id}")
        return self._load_metadata(path)

    def update_paper_metadata(
        self,
        workspace_id: str,
        paper_id: str,
        metadata: PaperMetadata | dict[str, Any],
    ) -> PaperMetadata:
        """Apply editable metadata updates to one persisted paper record."""

        workspace = self.workspace_manager.get_workspace(workspace_id)
        path = self._metadata_path_for_paper(workspace_id, paper_id)
        lock = self._workspace_child(workspace, "papers", "imports", "import-log.lock")
        with exclusive_writer(lock):
            if not path.is_file():
                raise MissingPaperSourceError(f"Paper metadata not found: {paper_id}")
            current = self._load_metadata(path)
            if current.id != paper_id:
                raise PaperMetadataError("Paper identity mismatch")
            if isinstance(metadata, PaperMetadata) and metadata.updated_at is not None:
                if metadata.updated_at != current.updated_at:
                    raise PaperMetadataError("Paper changed during editing; reload and retry")
            updated = replace(current)
            self._apply_editable_metadata(updated, metadata)
            # The default whole-second timestamp is not a safe edit token.
            updated.updated_at = datetime.now(timezone.utc)
            if current.updated_at and current.updated_at.tzinfo and updated.updated_at <= current.updated_at:
                updated.updated_at = current.updated_at + timedelta(microseconds=1)
            self._write_metadata(path, updated)
            try:
                self._refresh_citation(workspace, updated)
            except Exception:
                self._write_metadata(path, current)
                raise
            return updated

    def save_paper_metadata(
        self, workspace_id: str, metadata: PaperMetadata
    ) -> PaperMetadata:
        """Persist the editable fields without replacing the original's identity."""

        if not metadata.id:
            raise MissingPaperSourceError("Paper metadata id is required")
        updated = self.update_paper_metadata(workspace_id, metadata.id, metadata)
        metadata.updated_at = updated.updated_at
        return updated

    def delete_paper(self, workspace_id: str, paper_id: str) -> dict[str, Any]:
        """Delete one imported paper and synchronously remove its RAG chunks."""
        from core.services.rag import RAGService

        workspace = self.workspace_manager.get_workspace(workspace_id)
        metadata_path = self._metadata_path_for_paper(workspace_id, paper_id)
        lock = self._workspace_child(workspace, "papers", "imports", "import-log.lock")
        with exclusive_writer(lock):
            if not metadata_path.is_file():
                raise MissingPaperSourceError(f"Paper metadata not found: {paper_id}")
            metadata = self._load_metadata(metadata_path)
            if metadata.id != paper_id:
                raise MissingPaperSourceError("Paper metadata ID does not match requested paper")
            stored_path = self._original(workspace, metadata)
            removed_chunks = RAGService.remove_workspace_document(workspace.path, paper_id)
            stored_path.unlink(missing_ok=True)
            metadata_path.unlink()
        return {
            "status": "deleted",
            "paper_id": paper_id,
            "rag_chunks_removed": removed_chunks,
        }

    def _metadata_path_for_paper(self, workspace_id: str, paper_id: str) -> Path:
        workspace = self.workspace_manager.get_workspace(workspace_id)
        if not re.fullmatch(r"[a-f0-9]{64}", paper_id):
            raise MissingPaperSourceError("Invalid paper ID")
        return self._workspace_child(
            workspace, "papers", "metadata", f"{paper_id}.json"
        )

    def _workspace_child(self, workspace: WorkspaceInfo, *parts: str) -> Path:
        path = validate_path_in_project_root(
            workspace.path.joinpath(*parts), self.project_root
        )
        workspace_root = validate_path_in_project_root(
            workspace.path, self.project_root
        )
        if not path.is_relative_to(workspace_root):
            raise MissingPaperSourceError(
                f"Import destination escapes workspace: {path}"
            )
        return path

    def _apply_editable_metadata(
        self,
        paper_metadata: PaperMetadata,
        metadata: PaperMetadata | dict[str, Any] | None,
    ) -> None:
        for field in _EDITABLE_METADATA_FIELDS:
            value = _metadata_value(metadata, field)
            if value is None:
                continue
            if field in {"authors", "tags"}:
                if not isinstance(value, list) or not all(isinstance(item, str) for item in value):
                    raise PaperMetadataError(f"{field} must be a list of strings")
                value = list(value)
            elif not isinstance(value, str):
                raise PaperMetadataError(f"{field} must be a string")
            setattr(paper_metadata, field, value)

    def _find_metadata_duplicate(
        self,
        metadata_dir: Path,
        metadata: PaperMetadata | dict[str, Any] | None,
    ) -> tuple[Path, PaperMetadata, str] | None:
        new_doi = _normalize_doi(_metadata_value(metadata, "doi"))
        new_pmid = _normalize_pmid(_metadata_value(metadata, "pmid"))
        if new_doi is None and new_pmid is None:
            return None

        for candidate_path in sorted(metadata_dir.glob("*.json")):
            candidate_metadata = self._load_metadata(candidate_path)
            if (
                new_doi is not None
                and _normalize_doi(candidate_metadata.doi) == new_doi
            ):
                return candidate_path, candidate_metadata, "doi_already_imported"
            if (
                new_pmid is not None
                and _normalize_pmid(candidate_metadata.pmid) == new_pmid
            ):
                return candidate_path, candidate_metadata, "pmid_already_imported"
        return None

    def _log_duplicate_import(
        self,
        *,
        import_log_path: Path,
        imported_at: datetime,
        paper_id: str | None,
        sha256: str,
        source_path: Path,
        stored_path: Path | None,
        metadata_path: Path,
        duplicate_reason: str,
        index_status: str,
    ) -> None:
        log_record = {
            "event": "paper_import_duplicate",
            "index_status": index_status,
            "imported_at": imported_at,
            "paper_id": paper_id,
            "sha256": sha256,
            "source_path": source_path,
            "stored_path": stored_path,
            "metadata_path": metadata_path,
            "duplicate": True,
            "duplicate_reason": duplicate_reason,
        }
        with import_log_path.open("a", encoding="utf-8") as log_file:
            log_file.write(
                json.dumps(json_ready(log_record), ensure_ascii=False, sort_keys=True)
                + "\n"
            )

    def _load_metadata(self, metadata_path: Path) -> PaperMetadata:
        data = json.loads(read_snapshot(metadata_path))
        stored_path = data.get("stored_path")
        return PaperMetadata(
            id=data.get("id"),
            sha256=data.get("sha256"),
            stored_path=Path(stored_path) if stored_path else None,
            format=data.get("format"),
            imported_at=_parse_datetime(data.get("imported_at")),
            updated_at=_parse_datetime(data.get("updated_at")),
            title=data.get("title", ""),
            authors=list(data.get("authors") or []),
            doi=data.get("doi"),
            pmid=data.get("pmid"),
            notes=data.get("notes", ""),
            tags=list(data.get("tags") or []),
            pages=data.get("pages"),
        )

    def _write_metadata(self, metadata_path: Path, metadata: PaperMetadata) -> None:
        atomic_json_write(metadata_path, json_ready(metadata))
