"""Foundation helpers for guarded dangerous operations.

The helpers in this module mediate future dangerous operations through the
existing :class:`permission.engine.PermissionEngine` contract.  They do not
change default policies or execute user-facing workspace/import/RAG/TUI
behavior.
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
from typing import Any

from permission.audit import AuditLogger
from permission.access_mode import AccessModePolicy, FileAccessOperation, normalize_file_operation
from permission.engine import PermissionEngine
from permission.policy import PermissionResult

from core.path_safety import (
    reject_sensitive_content,
    validate_destructive_path,
    validate_path_in_project_root,
    validate_sandbox_write_path,
)


class DangerousOperationDenied(PermissionError):
    """Raised when PermissionEngine denies a guarded dangerous operation."""


@dataclass(frozen=True)
class OperationAuditRecord:
    """Consistent audit metadata for guarded dangerous-operation decisions."""

    agent_id: str
    action: str
    resource: str
    result: str
    reason: str
    operation: str = "dangerous_operation"
    trace_id: str | None = None

    def to_context(self) -> dict[str, str]:
        """Return stable context fields for PermissionEngine hard-limit checks."""

        return {
            "operation": self.operation,
            "guard_result": self.result,
            "guard_reason": self.reason,
        }


@dataclass(frozen=True)
class OperationAuthorization:
    """Successful guarded-operation authorization result."""

    path: Path
    audit_record: OperationAuditRecord


def authorize_dangerous_operation(
    *,
    permission_engine: PermissionEngine,
    agent_id: str,
    action: str,
    path: str | Path,
    project_root: str | Path | None = None,
    context: dict[str, Any] | None = None,
    destructive: bool = False,
    audit_logger: AuditLogger | None = None,
    access_policy: AccessModePolicy | None = None,
    file_operation: FileAccessOperation | str | None = None,
    operation: str = "dangerous_operation",
    trace_id: str | None = None,
    content: str | bytes | None = None,
    allow_overwrite: bool = False,
    explicit_authorization: bool = False,
    risk_notice_acknowledged: bool = False,
) -> OperationAuthorization:
    """Validate and authorize a future dangerous operation.

    Path validation is performed first so invalid project-root targets are never
    presented as valid resources.  The existing PermissionEngine is then called
    with the resolved resource path; only its ``ALLOWED`` result authorizes the
    operation.  When an explicit ``audit_logger`` is provided, a consistent guard
    audit record is written for both allow and deny decisions in addition to any
    logging performed internally by PermissionEngine.
    """

    reject_sensitive_content(content)

    if file_operation is not None:
        file_operation = normalize_file_operation(file_operation)
        if file_operation == FileAccessOperation.DELETE:
            destructive = True
        if destructive and file_operation == FileAccessOperation.READ:
            raise DangerousOperationDenied("A destructive operation cannot request read-only access")

    if access_policy is None:
        resolved_path = (
            validate_destructive_path(path, project_root)
            if destructive
            else validate_path_in_project_root(path, project_root)
        )
    else:
        access_decision = access_policy.require_allowed(
            path,
            file_operation
            or (
                FileAccessOperation.DELETE if destructive else FileAccessOperation.WRITE
            ),
        )
        resolved_path = access_decision.path
        if (
            access_policy.mode.value == "sandbox"
            and access_decision.operation == FileAccessOperation.WRITE
        ):
            resolved_path = validate_sandbox_write_path(
                resolved_path,
                access_policy.project_root,
                writable_roots=access_policy.sandbox_writable_roots,
                allowed_extensions=access_policy.sandbox_allowed_extensions,
                allow_overwrite=allow_overwrite,
            )
        if destructive:
            try:
                resolved_path.relative_to(access_policy.project_root)
            except ValueError:
                pass
            else:
                validate_destructive_path(resolved_path, access_policy.project_root)
    resource = str(resolved_path)
    permission_context = dict(context or {})
    permission_context.setdefault("operation", operation)
    if access_policy is not None:
        # Supplemental metadata may raise the risk, never supply consent or
        # downgrade the operation the access policy actually checked.
        permission_context["access_mode"] = access_policy.mode.value
        permission_context["explicit_authorization"] = explicit_authorization
        permission_context["risk_notice_acknowledged"] = risk_notice_acknowledged
        permission_context["high_risk_operation"] = (
            destructive or bool(permission_context.get("high_risk_operation"))
        )

    permission_result = permission_engine.check(
        agent_id,
        action,
        resource,
        context=permission_context,
    )

    allowed = permission_result == PermissionResult.ALLOWED
    audit_record = OperationAuditRecord(
        agent_id=agent_id,
        action=action,
        resource=resource,
        result=permission_result.value,
        reason="permission_allowed" if allowed else "permission_denied",
        operation=operation,
        trace_id=trace_id,
    )
    if audit_logger is not None:
        audit_logger.log(
            agent_id=audit_record.agent_id,
            action=audit_record.action,
            resource=audit_record.resource,
            result=audit_record.result,
            reason=audit_record.reason,
            trace_id=audit_record.trace_id,
            context=permission_context,
        )

    if not allowed:
        raise DangerousOperationDenied(
            f"Dangerous operation denied: {action} {resource}"
        )

    return OperationAuthorization(path=resolved_path, audit_record=audit_record)
