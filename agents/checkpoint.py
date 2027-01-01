"""检查点管理 — 结构化、可审计、敏感信息脱敏。"""

from __future__ import annotations
import json
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from permission.redaction import REDACTION_PLACEHOLDER, is_sensitive_key, redact_sensitive
from permission.state_files import atomic_write, read_snapshot, state_path


def sanitize_for_checkpoint(value: Any, max_string: int = 500) -> Any:
    """Return a JSON-safe summary with common secret fields redacted."""
    if isinstance(value, dict):
        return {
            str(k): REDACTION_PLACEHOLDER
            if is_sensitive_key(k, allow_env_names=False)
            else sanitize_for_checkpoint(v, max_string)
            for k, v in value.items()
        }
    if isinstance(value, list):
        return [sanitize_for_checkpoint(item, max_string) for item in value[:20]]
    if isinstance(value, tuple):
        return [sanitize_for_checkpoint(item, max_string) for item in value[:20]]
    if isinstance(value, (int, float, bool)) or value is None:
        return value
    # Redact before shortening: otherwise a split credential may no longer
    # match the redactor and its prefix would survive in the saved summary.
    text = redact_sensitive(value if isinstance(value, str) else repr(value))
    return text if len(text) <= max_string else text[:max_string] + "...[truncated]"


@dataclass(frozen=True, slots=True)
class CheckpointScan:
    """Parsed checkpoint steps and non-fatal storage warnings for one task."""

    task_id: str
    steps: list[dict[str, Any]]
    warnings: list[dict[str, Any]]
    error: str | None = None


class CheckpointRepository:
    """Single checkpoint reader shared by agents and the Harness plugin."""

    def __init__(self, base_dir: Path):
        self.base_dir = Path(base_dir)

    def task_ids(self) -> list[str]:
        if not self.base_dir.exists():
            return []
        tasks = []
        for path in self.base_dir.iterdir():
            try:
                if state_path(self.base_dir, path.name).is_dir():
                    tasks.append(path.name)
            except ValueError:
                continue
        return sorted(tasks)

    def status_path(self, task_id: str, step: int) -> Path:
        if isinstance(step, bool) or not isinstance(step, int) or step < 0:
            raise ValueError("Checkpoint step must be a non-negative integer")
        return state_path(self.base_dir, task_id, f"step-{step}", "status.json")

    def read(self, task_id: str, step: int) -> dict[str, Any] | None:
        status_file = self.status_path(task_id, step)
        if not status_file.is_file():
            return None
        loaded = json.loads(read_snapshot(status_file))
        return loaded if isinstance(loaded, dict) else None

    def step_numbers(self, task_id: str) -> list[int]:
        """Include incomplete steps so an append never overwrites their evidence."""
        task_dir = state_path(self.base_dir, task_id)
        if not task_dir.is_dir():
            return []
        numbers = []
        for path in task_dir.iterdir():
            suffix = path.name.removeprefix("step-")
            if path.name.startswith("step-") and suffix.isascii() and suffix.isdigit():
                numbers.append(int(suffix))
        return numbers

    def latest(self, task_id: str) -> tuple[int, dict[str, Any]] | None:
        """Read only as many snapshots as needed for recovery, not the full audit."""
        for number in sorted(self.step_numbers(task_id), reverse=True):
            try:
                snapshot = self.read(task_id, number)
            except (ValueError, NotADirectoryError):
                continue
            if snapshot is not None:
                return number, snapshot
        return None

    def scan(self, task_id: str) -> CheckpointScan:
        task_dir = state_path(self.base_dir, task_id)
        if not task_dir.exists():
            return CheckpointScan(task_id, [], [], "Task directory not found")
        if not task_dir.is_dir():
            return CheckpointScan(task_id, [], [], "Task path is not a directory")
        steps: list[dict[str, Any]] = []
        warnings: list[dict[str, Any]] = []
        for step_dir in task_dir.iterdir():
            if not step_dir.name.startswith("step-"):
                continue
            suffix = step_dir.name.removeprefix("step-")
            if not (suffix.isascii() and suffix.isdigit() and str(int(suffix)) == suffix):
                warnings.append(
                    self._warning(
                        step_dir,
                        "invalid_step_name",
                        "step directory suffix must be a canonical non-negative integer",
                    )
                )
                continue
            step = int(suffix)
            try:
                status_file = state_path(task_dir, step_dir.name, "status.json")
            except (ValueError, NotADirectoryError):
                warnings.append(self._warning(step_dir, "unsafe_step", "invalid checkpoint path", step=step))
                continue
            if not status_file.is_file():
                warnings.append(
                    self._warning(
                        step_dir, "missing_status", "step directory has no status.json"
                    )
                )
                continue
            try:
                data = json.loads(read_snapshot(status_file))
            except (UnicodeError, json.JSONDecodeError) as exc:
                warnings.append(
                    self._warning(status_file, "malformed_json", str(exc), step=step)
                )
                continue
            if not isinstance(data, dict):
                warnings.append(
                    self._warning(
                        status_file,
                        "non_object_json",
                        "status.json must contain an object",
                        step=step,
                    )
                )
                continue
            steps.append({"step": step, "state": data.get("state", "unknown")})
        steps.sort(key=lambda item: int(item["step"]))
        return CheckpointScan(task_id, steps, warnings)

    @staticmethod
    def _warning(
        path: Path, code: str, message: str, *, step: int | None = None
    ) -> dict[str, Any]:
        warning: dict[str, Any] = {"path": str(path), "code": code, "message": message}
        if step is not None:
            warning["step"] = step
        return warning


class CheckpointManager:
    def __init__(self, base_dir: Path):
        self.base_dir = Path(base_dir)
        self.base_dir.mkdir(parents=True, exist_ok=True)
        self.repository = CheckpointRepository(self.base_dir)

    def save(
        self,
        task_id: str,
        step: int,
        state: str,
        result: dict[str, Any] | None = None,
        *,
        agent_id: str | None = None,
        status: str | None = None,
        input_data: dict[str, Any] | None = None,
        output_data: dict[str, Any] | None = None,
        error: Any = None,
        recoverable: bool | None = None,
        not_recoverable_reason: str | None = None,
        stage_history: list[dict[str, Any]] | None = None,
    ) -> Path:
        status_file = self.repository.status_path(task_id, step)
        step_dir = status_file.parent
        step_dir.mkdir(parents=True, exist_ok=True)
        safe_result = sanitize_for_checkpoint(result or {})
        checkpoint = {
            "task_id": task_id,
            "agent_id": agent_id,
            "step": step,
            "state": state,
            "status": status or state,
            "timestamp": datetime.now(timezone.utc).replace(microsecond=0).isoformat(),
            "input_summary": sanitize_for_checkpoint(input_data or {}),
            "output_summary": sanitize_for_checkpoint(
                output_data if output_data is not None else safe_result
            ),
            "error_summary": sanitize_for_checkpoint(error)
            if error is not None
            else None,
            "recoverable": recoverable,
            "not_recoverable_reason": sanitize_for_checkpoint(not_recoverable_reason),
            "stage_history": sanitize_for_checkpoint(stage_history or []),
            "result": safe_result,
        }
        # Publish only a complete checkpoint; a failed serialization or write
        # must not erase the last usable status for this step.
        atomic_write(status_file, json.dumps(checkpoint, ensure_ascii=False).encode("utf-8"))
        return step_dir

    def load(self, task_id: str, step: int) -> dict[str, Any] | None:
        return self.repository.read(task_id, step)

    def load_latest(self, task_id: str) -> dict[str, Any] | None:
        latest = self.repository.latest(task_id)
        return latest[1] if latest else None

    def get_latest_step(self, task_id: str) -> int | None:
        latest = self.repository.latest(task_id)
        return latest[0] if latest else None

    def next_step(self, task_id: str) -> int:
        return max(self.repository.step_numbers(task_id), default=0) + 1

    def recovery_report(self, task_id: str) -> dict[str, Any]:
        checkpoint = self.load_latest(task_id)
        if checkpoint is None:
            return {
                "task_id": task_id,
                "status": "not_recoverable",
                "recoverable": False,
                "reason": "No checkpoint found for task.",
            }
        if checkpoint.get("recoverable") is False:
            return {
                "task_id": task_id,
                "status": "not_recoverable",
                "recoverable": False,
                "reason": checkpoint.get("not_recoverable_reason")
                or "Latest checkpoint is marked not recoverable.",
                "checkpoint": checkpoint,
            }
        if (
            checkpoint.get("state") in {"completed", "failed"}
            and checkpoint.get("recoverable") is not True
        ):
            return {
                "task_id": task_id,
                "status": "not_recoverable",
                "recoverable": False,
                "reason": f"Terminal state cannot be resumed: {checkpoint.get('state')}",
                "checkpoint": checkpoint,
            }
        return {
            "task_id": task_id,
            "status": "recoverable",
            "recoverable": True,
            "checkpoint": checkpoint,
        }
