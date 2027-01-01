"""Workspace, paper/RAG, and experience research application services."""

from __future__ import annotations

import json
import re
from hashlib import sha256
from functools import partial
from pathlib import Path
from typing import Any, Callable, cast

import yaml

from core.experience import (
    ExperienceError,
    ExperienceScope,
    ExperienceStore,
    ExportFormat,
)
from core.config_center import resolve_config_path
from core.operation_guard import authorize_dangerous_operation
from core.paper_import.contracts import (
    MissingPaperSourceError,
    PaperImportError,
    PaperImportResult,
    PaperMetadata,
    UnsupportedPaperFormatError,
)
from core.paper_import.enrichment import PaperEnricher, PaperEnrichmentResult
from core.paper_import.importer import PaperImporter
from core.paper_import.online import OnlinePaperClient, OnlinePaperError
from core.paper_import.reader import PaperMatches, PaperPage, StaleWorkspaceError
from core.path_safety import reject_sensitive_content, validate_destructive_path
from core.secure_files import atomic_write, exclusive_writer, read_snapshot, read_snapshot_bytes, state_path
from core.self_evolution import ARTIFACT_TYPE_WHITELIST, SelfEvolutionService
from core.time_utils import utc_now
from core.workspace import (
    InvalidWorkspaceId,
    WorkspaceError,
    WorkspaceInfo,
    WorkspaceManager,
    WorkspaceNotFoundError,
    validate_workspace_id,
)
from permission.audit import AuditLogger
from permission.engine import PermissionEngine
from permission.policy import ensure_default_policy_in

from . import result as _result
from .result import ServiceResult


class WorkspaceService:
    """Own workspace use cases, including guarded destructive deletion."""

    require_data = staticmethod(
        partial(
            _result._require_data,
            "Workspace service failed",
            {
                "permission_denied": PermissionError,
                "required_file_missing": FileNotFoundError,
                "workspace_not_found": WorkspaceNotFoundError,
            },
        )
    )
    _meta = staticmethod(partial(_result._service_meta, "workspace"))

    def __init__(
        self,
        project_root: str | Path | None = None,
        *,
        config_path: str | Path | None = None,
    ) -> None:
        self.manager = WorkspaceManager(project_root)
        self.project_root = self.manager.project_root
        self.config_path = (
            Path(config_path)
            if config_path
            else resolve_config_path(self.project_root)
        )
        self.state_root = self.config_path.parent

    def create(
        self,
        workspace_id: str,
        *,
        name: str | None = None,
        fail_if_exists: bool = False,
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        try:
            slug = validate_workspace_id(workspace_id)
            if fail_if_exists:
                try:
                    self.manager.get_workspace(slug)
                except WorkspaceNotFoundError:
                    pass
                else:
                    return ServiceResult.failure(
                        "workspace_exists",
                        f"Workspace already exists: {slug}",
                        request_id=request_id,
                        details={"workspace_id": slug},
                        meta=self._meta("create"),
                    )
            info = self.manager.initialize_workspace_atomic(slug, name=name)
            return ServiceResult.success(
                self._workspace_data(info),
                request_id=request_id,
                meta=self._meta("create"),
            )
        except (InvalidWorkspaceId, WorkspaceError, OSError, yaml.YAMLError) as exc:
            return self._exception_result(exc, "create", request_id)
        except Exception as exc:
            return self._unexpected_result(exc, "create", request_id)

    def list(
        self, *, request_id: str | None = None
    ) -> ServiceResult[list[dict[str, Any]]]:
        try:
            data = [
                self._workspace_data(info) for info in self.manager.list_workspaces()
            ]
            return ServiceResult.success(
                data, request_id=request_id, meta=self._meta("list")
            )
        except (WorkspaceError, OSError, yaml.YAMLError) as exc:
            return self._exception_result(exc, "list", request_id)
        except Exception as exc:
            return self._unexpected_result(exc, "list", request_id)

    def show(
        self, workspace_id: str, *, request_id: str | None = None
    ) -> ServiceResult[dict[str, Any]]:
        try:
            info = self.manager.get_workspace(workspace_id)
            return ServiceResult.success(
                self._workspace_data(info),
                request_id=request_id,
                meta=self._meta("show"),
            )
        except (InvalidWorkspaceId, WorkspaceError, OSError, yaml.YAMLError) as exc:
            return self._exception_result(exc, "show", request_id)
        except Exception as exc:
            return self._unexpected_result(exc, "show", request_id)

    def save_selection(
        self,
        workspace_id: str,
        selected_workspace_id: str | None = None,
        *,
        request_id: str | None = None,
    ) -> ServiceResult[str]:
        try:
            path = self.manager.save_recent_selection(
                workspace_id, selected_workspace_id
            )
            return ServiceResult.success(
                str(path), request_id=request_id, meta=self._meta("save_selection")
            )
        except (InvalidWorkspaceId, WorkspaceError, OSError, yaml.YAMLError) as exc:
            return self._exception_result(exc, "save_selection", request_id)
        except Exception as exc:
            return self._unexpected_result(exc, "save_selection", request_id)

    def load_selection(
        self, workspace_id: str, *, request_id: str | None = None
    ) -> ServiceResult[str | None]:
        try:
            selected = self.manager.load_recent_selection(workspace_id)
            return ServiceResult.success(
                selected, request_id=request_id, meta=self._meta("load_selection")
            )
        except (InvalidWorkspaceId, WorkspaceError, OSError, yaml.YAMLError) as exc:
            return self._exception_result(exc, "load_selection", request_id)
        except Exception as exc:
            return self._unexpected_result(exc, "load_selection", request_id)

    def delete(
        self,
        workspace_id: str,
        *,
        confirm: str,
        agent_id: str = "delta",
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        operation = "delete"
        try:
            slug = validate_workspace_id(workspace_id)
            workspace_path = self.manager.workspace_path(slug)
            policies_dir = self.state_root / "policies"
            audit_path = policies_dir / "audit.jsonl"
            audit_logger = AuditLogger(audit_path)
            if confirm != slug:
                audit_logger.log(
                    agent_id=agent_id,
                    action="workspace.delete",
                    resource=str(workspace_path),
                    result="cancelled",
                    reason="confirmation_mismatch",
                )
                return ServiceResult.failure(
                    "confirmation_mismatch",
                    "--confirm must exactly match --workspace for deletion",
                    request_id=request_id,
                    details={"workspace_id": slug},
                    meta=self._meta(operation),
                )

            self.manager.get_workspace(slug)
            if workspace_path != self.manager.workspace_anchor(slug):
                audit_logger.log(
                    agent_id=agent_id,
                    action="workspace.delete",
                    resource=str(workspace_path),
                    result="denied",
                    reason="linked_workspace",
                )
                raise PermissionError("Cannot delete a linked workspace target")
            safe_path = validate_destructive_path(workspace_path, self.project_root)
            ensure_default_policy_in(policies_dir, source_root=self.project_root)
            authorization = authorize_dangerous_operation(
                permission_engine=PermissionEngine(policies_dir, audit_path),
                agent_id=agent_id,
                action="workspace.delete",
                path=safe_path,
                project_root=self.project_root,
                context={"workspace_id": slug},
                destructive=True,
                audit_logger=audit_logger,
                operation="workspace_delete",
            )
            self.manager.delete_workspace_atomic(authorization.path)
            return ServiceResult.success(
                {
                    "status": "deleted",
                    "id": slug,
                    "path": str(authorization.path),
                },
                request_id=request_id,
                meta=self._meta(operation),
            )
        except PermissionError as exc:
            return ServiceResult.failure(
                "permission_denied",
                str(exc),
                request_id=request_id,
                meta=self._meta(operation),
            )
        except FileNotFoundError as exc:
            return ServiceResult.failure(
                "required_file_missing",
                str(exc),
                request_id=request_id,
                meta=self._meta(operation),
            )
        except (InvalidWorkspaceId, WorkspaceError, OSError, yaml.YAMLError) as exc:
            return self._exception_result(exc, operation, request_id)
        except Exception as exc:
            return self._unexpected_result(exc, operation, request_id)

    def _exception_result(
        self, exc: Exception, operation: str, request_id: str | None
    ) -> ServiceResult[Any]:
        if isinstance(exc, InvalidWorkspaceId):
            code = "invalid_workspace_id"
        elif isinstance(exc, WorkspaceNotFoundError):
            code = "workspace_not_found"
        else:
            code = "workspace_error"
        return ServiceResult.failure(
            code,
            str(exc),
            request_id=request_id,
            meta=self._meta(operation),
        )

    def _unexpected_result(
        self, exc: Exception, operation: str, request_id: str | None
    ) -> ServiceResult[Any]:
        return ServiceResult.failure(
            "internal_error",
            _result._safe_internal_message(exc, "Workspace service failed"),
            request_id=request_id,
            meta=self._meta(operation),
        )

    @staticmethod
    def _workspace_data(info: WorkspaceInfo) -> dict[str, Any]:
        metadata = info.metadata.to_dict()
        data: dict[str, Any] = {
            "id": info.id,
            "instance_id": info.metadata.instance_id,
            "path": str(info.path),
            "metadata": metadata,
        }
        display_name = metadata.get("display_name")
        if display_name is not None:
            data["name"] = display_name
        return data


class PaperRAGService:
    """Own paper import, metadata, and permission-gated enrichment use cases."""

    require_data = staticmethod(
        partial(
            _result._require_data,
            "Paper service failed",
            {
                "workspace_not_found": WorkspaceNotFoundError,
                "unsupported_paper_format": UnsupportedPaperFormatError,
                "paper_source_missing": MissingPaperSourceError,
                "paper_not_found": MissingPaperSourceError,
            },
        )
    )
    _meta = staticmethod(partial(_result._service_meta, "paper_rag"))

    def __init__(
        self,
        project_root: str | Path | None = None,
        *,
        online_client: OnlinePaperClient | None = None,
        config_path: str | Path | None = None,
    ) -> None:
        self.importer = PaperImporter(project_root, config_path=config_path)
        self.project_root = self.importer.project_root
        self.config_path = self.importer.config_path
        self.online_client = online_client or OnlinePaperClient()

    def search_online(
        self,
        query: str,
        *,
        source: str = "pubmed",
        limit: int = 10,
        request_id: str | None = None,
    ) -> ServiceResult[list[dict[str, Any]]]:
        return self._call(
            "search_online",
            request_id,
            lambda: [
                record.to_dict()
                for record in self.online_client.search(
                    query, source=source, limit=limit
                )
            ],
            source=source,
        )

    def import_online(
        self,
        workspace_id: str,
        source: str,
        external_id: str,
        *,
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        def action() -> dict[str, Any]:
            record = self.online_client.get(source, external_id)
            cache = state_path(self.config_path.parent, "paper-import-cache")
            cache.mkdir(parents=True, exist_ok=True)
            cache_key = sha256(
                f"{record.source}\0{record.external_id}".encode("utf-8")
            ).hexdigest()
            content = "\n".join(
                    [
                        f"# {record.title}",
                        "",
                        f"- 来源：{record.source}",
                        f"- 标识：{record.external_id}",
                        f"- 作者：{', '.join(record.authors)}",
                        f"- 期刊：{record.journal}",
                        f"- 发表时间：{record.published}",
                        f"- DOI：{record.doi or ''}",
                        f"- PMID：{record.pmid or ''}",
                        f"- 链接：{record.url}",
                        "",
                        "## 摘要",
                        "",
                        record.abstract or "该数据源未提供摘要。",
                        "",
                    ]
                )
            # Serialise this identifier through import so one failing retry
            # cannot delete or restore over another workspace's successful copy.
            with exclusive_writer(state_path(cache, f"{cache_key}.lock")):
                source_path = state_path(cache, f"{record.source}-{cache_key}.md")
                previous = read_snapshot_bytes(source_path) if source_path.exists() else None
                atomic_write(source_path, content.encode("utf-8"))
                try:
                    imported = self.importer.import_file(
                        workspace_id,
                        source_path,
                        {
                            "title": record.title,
                            "authors": list(record.authors),
                            "doi": record.doi,
                            "pmid": record.pmid,
                            "notes": (
                                f"从 {record.source} 在线检索并导入；"
                                f"原始链接：{record.url}"
                            ),
                            "tags": ["online-import", record.source],
                        },
                    )
                except Exception:
                    if previous is None:
                        source_path.unlink(missing_ok=True)
                    else:
                        atomic_write(source_path, previous)
                    raise
            return {
                **self.import_payload(imported),
                "online_source": record.to_dict(),
            }

        return self._call(
            "import_online",
            request_id,
            action,
            workspace_id=workspace_id,
            source=source,
        )

    def import_paper(
        self,
        workspace_id: str,
        source_path: str | Path,
        metadata: dict[str, Any] | None = None,
        *,
        enrich: bool = False,
        confirm_enrich: bool = False,
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        operation = "import_paper"

        def action() -> dict[str, Any]:
            imported = self.importer.import_file(
                workspace_id, source_path, metadata or {}
            )
            warnings = list(imported.warnings)
            if enrich:
                enrichment = self._enrich(imported.metadata, confirm_enrich)
                if enrichment.status == "enriched":
                    self.importer.save_paper_metadata(
                        workspace_id, enrichment.metadata
                    )
                if enrichment.warning:
                    warnings.append(enrichment.warning)
            return self.import_payload(imported, warnings=warnings)

        return self._call(operation, request_id, action, workspace_id=workspace_id)

    def list_papers(
        self, workspace_id: str, *, request_id: str | None = None
    ) -> ServiceResult[list[dict[str, Any]]]:
        return self._call(
            "list_papers",
            request_id,
            lambda: [
                self._readable_metadata(workspace_id, paper)
                for paper in self.importer.list_papers(workspace_id)
            ],
            workspace_id=workspace_id,
        )

    def show_paper(
        self,
        workspace_id: str,
        paper_id: str,
        *,
        instance: str | None = None,
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        def action() -> dict[str, Any]:
            paper = self.importer.get_paper(workspace_id, paper_id)
            if paper.id != paper_id:
                raise MissingPaperSourceError("论文标识无效。")
            result = self._readable_metadata(workspace_id, paper)
            if instance is not None and self.importer.workspace_manager.load_metadata(workspace_id).instance_id != instance:
                raise StaleWorkspaceError("工作区已更换，请重新打开论文。")
            return result

        return self._call(
            "show_paper",
            request_id,
            action,
            workspace_id=workspace_id,
            paper_id=paper_id,
        )

    def _readable_metadata(self, workspace_id: str, paper: PaperMetadata) -> dict[str, Any]:
        return {
            **self.metadata_payload(paper),
            "pages": self.importer.page_count(workspace_id, paper),
        }

    def read_page(
        self, workspace_id: str, paper_id: str, page: int, *, instance: str | None = None
    ) -> ServiceResult[PaperPage]:
        return self._call(
            "read_page", None,
            lambda: self.importer.read_page(workspace_id, paper_id, page, instance=instance),
        )

    def find_in_paper(
        self, workspace_id: str, paper_id: str, query: str, *, instance: str,
        cancelled: Callable[[], bool] | None = None,
    ) -> ServiceResult[PaperMatches]:
        return self._call(
            "find_in_paper", None,
            lambda: self.importer.find_in_paper(
                workspace_id, paper_id, query, instance=instance, cancelled=cancelled,
            ),
        )

    def edit_metadata(
        self,
        workspace_id: str,
        paper_id: str,
        metadata: dict[str, Any],
        *,
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "edit_metadata",
            request_id,
            lambda: self.metadata_payload(
                self.importer.update_paper_metadata(
                    workspace_id, paper_id, metadata
                )
            ),
            workspace_id=workspace_id,
            paper_id=paper_id,
        )

    def delete_paper(
        self,
        workspace_id: str,
        paper_id: str,
        *,
        confirm: str,
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        if confirm != paper_id:
            return ServiceResult.failure(
                "confirmation_mismatch",
                "confirm must exactly match the paper id",
                request_id=request_id,
                meta=self._meta("delete_paper"),
            )
        return self._call(
            "delete_paper",
            request_id,
            lambda: self.importer.delete_paper(workspace_id, paper_id),
            workspace_id=workspace_id,
            paper_id=paper_id,
        )

    def enrich_metadata(
        self,
        workspace_id: str,
        paper_id: str,
        *,
        confirm: bool,
        request_id: str | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        operation = "enrich_metadata"

        def action() -> dict[str, Any]:
            metadata = self.importer.get_paper(workspace_id, paper_id)
            enrichment = self._enrich(metadata, confirm)
            if enrichment.status == "enriched":
                self.importer.save_paper_metadata(
                    workspace_id, enrichment.metadata
                )
            return self.enrichment_payload(enrichment)

        return self._call(
            operation,
            request_id,
            action,
            workspace_id=workspace_id,
            paper_id=paper_id,
        )

    def _enrich(
        self, metadata: PaperMetadata, confirmed: bool
    ) -> PaperEnrichmentResult:
        policies = self.config_path.parent / "policies"
        ensure_default_policy_in(policies, source_root=self.project_root)
        audit_log = policies / "audit.jsonl"
        return PaperEnricher(
            PermissionEngine(policies, audit_log),
            AuditLogger(audit_log),
        ).enrich(metadata, confirmed=confirmed)

    def _call(
        self,
        operation: str,
        request_id: str | None,
        action: Callable[[], Any],
        **details: str,
    ) -> ServiceResult[Any]:
        try:
            return ServiceResult.success(
                action(), request_id=request_id, meta=self._meta(operation)
            )
        except (
            PaperImportError,
            OnlinePaperError,
            InvalidWorkspaceId,
            WorkspaceError,
            ValueError,
            OSError,
        ) as exc:
            return self._expected_failure(
                exc, operation, request_id, details
            )
        except Exception as exc:
            return ServiceResult.failure(
                "internal_error",
                _result._safe_internal_message(exc, "Paper service failed"),
                request_id=request_id,
                details=details,
                meta=self._meta(operation),
            )

    def _expected_failure(
        self,
        exc: Exception,
        operation: str,
        request_id: str | None,
        details: dict[str, str],
    ) -> ServiceResult[Any]:
        if isinstance(exc, StaleWorkspaceError):
            code = "stale_workspace"
        elif isinstance(exc, WorkspaceNotFoundError):
            code = "workspace_not_found"
        elif isinstance(exc, UnsupportedPaperFormatError):
            code = "unsupported_paper_format"
        elif isinstance(exc, MissingPaperSourceError) or (
            operation in {"read_page", "find_in_paper"} and isinstance(exc, FileNotFoundError)
        ):
            code = (
                "paper_not_found"
                if operation
                in {"show_paper", "edit_metadata", "enrich_metadata", "delete_paper", "read_page", "find_in_paper"}
                else "paper_source_missing"
            )
        elif isinstance(exc, InvalidWorkspaceId):
            code = "invalid_workspace_id"
        elif isinstance(exc, OnlinePaperError):
            code = "online_paper_unavailable"
        elif isinstance(exc, ValueError):
            code = "invalid_paper_request"
        else:
            code = "paper_error"
        message = str(exc)
        if operation in {"read_page", "find_in_paper"}:
            message = {
                "workspace_not_found": "找不到所选工作区。",
                "paper_not_found": "论文原件缺失或已更改，请重新导入。",
                "invalid_paper_request": "请检查查找内容。" if operation == "find_in_paper" else "页码或原文无效，请重新打开论文。",
                "invalid_workspace_id": "工作区标识无效。",
                "paper_error": "原文暂时无法读取，请稍后重试。",
            }.get(code, message)
        return ServiceResult.failure(
            code, message, request_id=request_id, details=details, meta=self._meta(operation),
        )

    @staticmethod
    def import_payload(
        imported: PaperImportResult, *, warnings: list[str] | None = None
    ) -> dict[str, Any]:
        return {
            "metadata": PaperRAGService.metadata_payload(imported.metadata),
            "index_status": imported.status,
            "source_path": str(imported.source_path) if imported.source_path else None,
            "warnings": warnings if warnings is not None else list(imported.warnings),
            "duplicate": imported.duplicate,
            "duplicate_reason": imported.duplicate_reason,
        }

    @staticmethod
    def enrichment_payload(enrichment: PaperEnrichmentResult) -> dict[str, Any]:
        return {
            "status": enrichment.status,
            "warning": enrichment.warning,
            "applied_fields": list(enrichment.applied_fields),
            "metadata": PaperRAGService.metadata_payload(enrichment.metadata),
        }

    @staticmethod
    def metadata_payload(metadata: PaperMetadata) -> dict[str, Any]:
        return {
            "id": metadata.id,
            "sha256": metadata.sha256,
            "stored_path": str(metadata.stored_path) if metadata.stored_path else None,
            "format": metadata.format,
            "imported_at": metadata.imported_at.isoformat()
            if metadata.imported_at
            else None,
            "updated_at": metadata.updated_at.isoformat()
            if metadata.updated_at
            else None,
            "title": metadata.title,
            "authors": list(metadata.authors),
            "doi": metadata.doi,
            "pmid": metadata.pmid,
            "notes": metadata.notes,
            "tags": list(metadata.tags),
        }


class ExperienceEvolutionService:
    """Own confirmed experience CRUD and guarded self-evolution generation."""

    require_data = staticmethod(
        partial(_result._require_data, "Experience service failed", {})
    )
    _meta = staticmethod(partial(_result._service_meta, "experience_evolution"))

    def __init__(
        self,
        project_root: str | Path | None = None,
        *,
        config_path: str | Path | None = None,
    ) -> None:
        self.store = ExperienceStore(project_root)
        self.project_root = self.store.project_root
        self.config_path = (
            Path(config_path)
            if config_path
            else resolve_config_path(self.project_root)
        )
        self.state_root = self.config_path.parent
        self.evolution = SelfEvolutionService(self.project_root, state_root=self.state_root)

    def suggest_experience(
        self,
        workspace_id: str,
        summary: str,
        *,
        title: str | None = None,
        tags: list[str] | None = None,
        metadata: dict[str, Any] | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "suggest_experience",
            lambda: {
                **self.store.suggest_classification(
                    workspace_id=workspace_id,
                    title=title,
                    summary=summary,
                    tags=tags,
                    metadata=metadata,
                ).to_dict(),
                "workspace_id": workspace_id,
            },
        )

    def add_experience(
        self,
        workspace_id: str,
        scope: str,
        title: str,
        summary: str,
        *,
        tags: list[str] | None = None,
        confirm: bool,
        source: dict[str, Any] | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        if confirm is not True:
            return ServiceResult.failure(
                "confirmation_required",
                "experience add requires explicit confirmation",
                meta=self._meta("add_experience"),
            )
        return self._call(
            "add_experience",
            lambda: self.store.confirm_classification(
                workspace_id=workspace_id,
                scope=self._scope(scope),
                title=title,
                summary=summary,
                tags=tags,
                source=source,
            ).to_dict(),
        )

    def list_experiences(
        self, workspace_id: str, *, include_general: bool = False
    ) -> ServiceResult[list[dict[str, Any]]]:
        return self._call(
            "list_experiences",
            lambda: [
                record.to_dict()
                for record in self.store.list_experiences(
                    workspace_id, include_general=include_general
                )
            ],
        )

    def view_experience(
        self, record_id: str, workspace_id: str, scope: str | None = None
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "view_experience",
            lambda: self.store.get_experience(
                record_id,
                workspace_id=workspace_id,
                scope=self._scope(scope) if scope is not None else None,
            ).to_dict(),
        )

    def edit_experience(
        self,
        record_id: str,
        workspace_id: str,
        scope: str,
        *,
        title: str | None = None,
        summary: str | None = None,
        tags: list[str] | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "edit_experience",
            lambda: self.store.edit_experience(
                record_id,
                workspace_id=workspace_id,
                scope=self._scope(scope),
                title=title,
                summary=summary,
                tags=tags,
            ).to_dict(),
        )

    def delete_experience(
        self,
        record_id: str,
        workspace_id: str,
        scope: str,
        *,
        confirm: str,
    ) -> ServiceResult[dict[str, Any]]:
        if confirm != record_id:
            return ServiceResult.failure(
                "confirmation_mismatch",
                "--confirm must exactly match the experience id",
                meta=self._meta("delete_experience"),
            )

        def action() -> dict[str, Any]:
            deleted = self.store.delete_experience(
                record_id,
                workspace_id=workspace_id,
                scope=self._scope(scope),
            )
            return {"status": "deleted", "id": deleted.id, "scope": deleted.scope}

        return self._call("delete_experience", action)

    def export_experiences(
        self,
        workspace_id: str,
        format: str,
        *,
        include_general: bool = False,
        path: str | Path | None = None,
    ) -> ServiceResult[str]:
        return self._call(
            "export_experiences",
            lambda: self.store.export_experiences(
                workspace_id=workspace_id,
                format=self._format(format),
                include_general=include_general,
                path=path,
            ),
        )

    def generate_evolution(
        self,
        *,
        instruction: str,
        artifact_type: str,
        output: str | Path,
        access_mode: str = "sandbox",
        experience_source: Any | None = None,
        workspace_id: str | None = None,
        confirmed: bool = False,
        overwrite: bool = False,
        confirm_full_access: bool = False,
        acknowledge_risk: bool = False,
        metadata: dict[str, Any] | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        audit_path = self.state_root / "policies" / "audit.jsonl"
        return self._call(
            "generate_evolution",
            lambda: self.evolution.generate(
                user_intent=instruction,
                artifact_type=artifact_type,
                output_path=output,
                access_mode=access_mode,
                experience_source=experience_source,
                workspace_id=workspace_id,
                confirmed=confirmed,
                overwrite=overwrite,
                audit_logger=AuditLogger(audit_path) if confirmed is True else None,
                full_access_confirmed=confirm_full_access,
                risk_notice_acknowledged=acknowledge_risk,
                metadata=metadata,
            ),
        )

    def recommend_evolution(
        self,
        instruction: str,
        *,
        artifact_type: str = "markdown",
        workspace_id: str | None = None,
        source: dict[str, Any] | None = None,
    ) -> ServiceResult[dict[str, Any]]:
        """Queue a safe preview recommendation for explicit human confirmation."""

        def action() -> dict[str, Any]:
            if not isinstance(instruction, str) or not instruction.strip():
                raise ValueError("self-evolution recommendation is empty")
            normalized = instruction.strip()
            reject_sensitive_content(normalized)
            if workspace_id is not None and (not isinstance(workspace_id, str) or "\0" in workspace_id):
                raise ValueError("invalid recommendation workspace")
            if artifact_type not in ARTIFACT_TYPE_WHITELIST:
                raise ValueError("unsupported self-evolution artifact type")
            # Preserve existing Markdown queue keys. Distinguish a workspace
            # literally named "global" from the project-wide queue.
            if artifact_type == "markdown" and workspace_id != "global":
                key = f"{workspace_id or 'global'}\0{normalized}"
            else:
                key = json.dumps([workspace_id or None, artifact_type, normalized])
            digest = sha256(key.encode("utf-8")).hexdigest()[:16]
            artifact_id = f"recommendation-{digest}"
            path = self._artifact_path(artifact_id)
            path.parent.mkdir(parents=True, exist_ok=True)
            payload = {
                "id": artifact_id,
                "type": artifact_type,
                "instruction": normalized,
                "status": "pending",
                "workspace_id": workspace_id,
                "source": source or {"kind": "manual"},
                "created_at": utc_now(),
                "output": self._artifact_output(artifact_id, artifact_type),
            }
            with exclusive_writer(state_path(path.parent, ".queue.lock")):
                if path.is_file():
                    existing = self._read_artifact(path)
                    if (existing["type"] != artifact_type or existing["instruction"] != normalized
                            or (existing.get("workspace_id") or None) != (workspace_id or None)):
                        raise ValueError("Recommendation already exists with different parameters")
                    return existing
                self._save_artifact(path, payload)
            return payload

        return self._call("recommend_evolution", action)

    def confirm_evolution(
        self, artifact_id: str
    ) -> ServiceResult[dict[str, Any]]:
        """Generate one queued recommendation only after a human confirms it."""

        def action() -> dict[str, Any]:
            path = self._artifact_path(artifact_id)
            if not path.is_file():
                raise FileNotFoundError("Recommendation not found")
            with exclusive_writer(state_path(path.parent, ".queue.lock")):
                return confirm(path)

        def confirm(path: Path) -> dict[str, Any]:
            payload = self._read_artifact(path)
            if payload.get("status") == "success":
                return payload
            # Never let an edited queue file redirect a confirmed write.
            payload["output"] = self._artifact_output(artifact_id, payload["type"])
            result = self.evolution.generate(
                user_intent=payload["instruction"],
                artifact_type=payload["type"],
                output_path=payload["output"],
                workspace_id=(
                    str(payload["workspace_id"])
                    if payload.get("workspace_id")
                    else None
                ),
                access_mode="sandbox",
                confirmed=True,
                audit_logger=AuditLogger(
                    self.state_root / "policies" / "audit.jsonl"
                ),
            )
            payload["status"] = result.get("status", "failed")
            payload["result"] = result
            payload["confirmed_at"] = utc_now()
            self._save_artifact(path, payload)
            return payload

        return self._call("confirm_evolution", action)

    def list_evolution_artifacts(self) -> ServiceResult[list[dict[str, Any]]]:
        def action() -> list[dict[str, Any]]:
            directory = state_path(self.state_root, "self-evolution", "recommendations")
            if not directory.is_dir():
                return []
            artifacts = []
            for path in sorted(directory.glob("*.json")):
                try:
                    data = self._read_artifact(state_path(directory, path.name))
                except (OSError, ValueError):
                    continue
                artifacts.append(
                    {
                        "id": path.stem,
                        "type": data.get("type", "unknown"),
                        "instruction": data.get("instruction", ""),
                        "status": data.get("status", "pending"),
                        "workspace_id": data.get("workspace_id"),
                    }
                )
            return artifacts

        return self._call("list_evolution_artifacts", action)

    def get_evolution_artifact(
        self, artifact_id: str
    ) -> ServiceResult[dict[str, Any]]:
        return self._call(
            "get_evolution_artifact",
            lambda: self._read_artifact(self._artifact_path(artifact_id)),
        )

    def delete_evolution_artifact(
        self, artifact_id: str
    ) -> ServiceResult[dict[str, Any]]:
        def action() -> dict[str, Any]:
            path = self._artifact_path(artifact_id)
            if not path.is_file():
                raise FileNotFoundError("Recommendation not found")
            with exclusive_writer(state_path(path.parent, ".queue.lock")):
                self._read_artifact(path)
                path.unlink()
            return {"success": True, "message": f"Artifact {artifact_id} deleted"}

        return self._call("delete_evolution_artifact", action)

    def _artifact_path(self, artifact_id: str) -> Path:
        if not isinstance(artifact_id, str) or not re.fullmatch(r"[A-Za-z0-9_-]+", artifact_id):
            raise ValueError("invalid self-evolution artifact id")
        return state_path(
            self.state_root, "self-evolution", "recommendations", f"{artifact_id}.json"
        )

    @staticmethod
    def _artifact_output(artifact_id: str, kind: str) -> str:
        suffix = {"markdown": ".md", "python_tool": ".py", "r_tool": ".R"}[kind]
        return f"self_evolution/generated/{artifact_id}{suffix}"

    @staticmethod
    def _read_artifact(path: Path) -> dict[str, Any]:
        if not path.is_file():
            raise FileNotFoundError("Recommendation not found")
        payload = json.loads(read_snapshot(path))
        if (not isinstance(payload, dict) or payload.get("id") != path.stem
                or payload.get("type") not in ARTIFACT_TYPE_WHITELIST
                or not isinstance(payload.get("instruction"), str)
                or payload.get("status") not in ("pending", "success", "failed")):
            raise ValueError("Invalid self-evolution recommendation")
        return payload

    @staticmethod
    def _save_artifact(path: Path, payload: dict[str, Any]) -> None:
        atomic_write(path, (json.dumps(payload, ensure_ascii=False) + "\n").encode("utf-8"))

    def _call(self, operation: str, action: Callable[[], Any]) -> ServiceResult[Any]:
        try:
            return ServiceResult.success(action(), meta=self._meta(operation))
        except (ExperienceError, WorkspaceError, OSError, ValueError) as exc:
            code = (
                "workspace_not_found"
                if isinstance(exc, WorkspaceNotFoundError)
                else "evolution_artifact_not_found"
                if isinstance(exc, FileNotFoundError)
                else "invalid_artifact_id"
                if isinstance(exc, ValueError)
                and "artifact id" in str(exc).lower()
                else "experience_error"
            )
            return ServiceResult.failure(
                code, str(exc), meta=self._meta(operation)
            )
        except Exception as exc:
            return ServiceResult.failure(
                "internal_error",
                _result._safe_internal_message(exc, "Experience service failed"),
                meta=self._meta(operation),
            )

    @staticmethod
    def _scope(value: str) -> ExperienceScope:
        if value not in {"general", "workspace"}:
            raise ValueError("experience scope must be one of: general, workspace")
        return cast(ExperienceScope, value)

    @staticmethod
    def _format(value: str) -> ExportFormat:
        if value not in {"json", "md"}:
            raise ValueError("experience export format must be one of: json, md")
        return cast(ExportFormat, value)
