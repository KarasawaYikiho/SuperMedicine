"""Human-readable, launch-scoped application logging."""

from __future__ import annotations

import builtins
import logging
import os
import re
import threading
from collections import deque
from collections.abc import Iterable, Iterator
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from core.logs.formatting import clean_log_text, event_code, event_lines, record_event, text_level
from permission.redaction import redact_path_for_display, redact_sensitive


DEFAULT_MAX_TOTAL_BYTES = 1024 * 1024 * 1024
ACTIVE_LOG_ENV = "SM_ACTIVE_LOG"
ACTIVE_LOG_SURFACE_ENV = "SM_LOG_SURFACE"
_SAFE_LOG_FILE = re.compile(
    r"^supermedicine-\d{8}-\d{6}(?:-[a-z0-9][a-z0-9-]{0,95})?(?:-\d+)?\.log$"
)
_SAFE_SUFFIX = re.compile(r"[^a-z0-9]+")
_LOG_LINE = re.compile(
    r"^\[(?P<severity>DEBUG|INFO|WARN|ERROR|CRITICAL|SUCCESS)\]"
    r"(?P<event>[A-Z][A-Z0-9_]*): (?P<message>.*)"
    r"\t\[(?P<created_at>[^\]]+)\] \[(?P<surface>[A-Z0-9_-]+)\] "
    r"\[(?P<module>[A-Za-z0-9_.-]+)\]$"
)
_LEGACY_LINE = re.compile(
    r"^\[(?P<created_at>[^\]]+)\] "
    r"\[(?P<severity>DEBUG|INFO|WARNING|ERROR|CRITICAL)\] "
    r"\[(?P<surface>[A-Z0-9_-]+)\] "
    r"\[(?P<module>[^\]]+)\] (?P<message>.*)$"
)
_WRITE_LOCK = threading.RLock()


class ApplicationLogError(ValueError):
    """Raised when an application log operation is unsafe or invalid."""


def normalize_surface(surface: str | None) -> str:
    value = str(surface or "SERVICE").strip().upper()
    value = re.sub(r"[^A-Z0-9_-]+", "-", value).strip("-")
    return value[:32] or "SERVICE"


def normalize_suffix(value: str | None) -> str:
    safe = _SAFE_SUFFIX.sub("-", str(value or "").strip().lower()).strip("-")
    return safe[:96]


def local_log_timestamp(now: datetime | None = None) -> str:
    return (now or datetime.now().astimezone()).strftime("%Y%m%d-%H%M%S")


def readable_log_timestamp(now: datetime | None = None) -> str:
    selected = now or datetime.now().astimezone()
    return selected.strftime("%Y-%m-%d %H:%M:%S.") + f"{selected.microsecond // 1000:03d}"


def _severity_name(value: str | int | None) -> str:
    level = text_level(value or "INFO")
    return "WARNING" if level == "WARN" else level


def format_readable_log_line(
    message: Any,
    *,
    severity: str | int = "INFO",
    surface: str = "SERVICE",
    module: str = "application",
    now: datetime | None = None,
    event: str | None = None,
) -> str:
    """Format a display line. Structured metadata stays outside the message."""
    return event_lines(message, severity, event or event_code(module))


def _match_line(raw: str) -> re.Match[str] | None:
    return _LOG_LINE.match(raw) or _LEGACY_LINE.match(raw)


def _entry_data(index: int, match: re.Match[str]) -> dict[str, Any]:
    data: dict[str, Any] = match.groupdict()
    data["event"] = data.get("event") or event_code(data["module"])
    data["severity"] = _severity_name(data["severity"])
    data["line"] = index
    data["message"] = clean_log_text(data["message"])
    data["display"] = event_lines(data["message"], data["severity"], data["event"])
    return data


@dataclass(slots=True)
class ApplicationLogSession:
    path: Path
    surface: str
    max_total_bytes: int
    owner: bool = True
    stopped: bool = False

    def write(
        self,
        severity: str | int,
        module: str,
        message: Any,
        *,
        surface: str | None = None,
        event: str | None = None,
    ) -> None:
        module = str(redact_sensitive(module))
        if not re.fullmatch(r"[A-Za-z0-9_.-]{1,96}", module):
            module = "application"
        body = format_readable_log_line(message, severity=severity, module=module, event=event)
        # Parse the last tab-delimited suffix only. Names remain case-sensitive
        # so two sessions with the same normalized event code stay distinct.
        suffix = (
            f"\t[{readable_log_timestamp()}] [{normalize_surface(surface or self.surface)}] "
            f"[{module}]\n"
        )
        lines = "".join(line + suffix for line in body.split("\n"))
        with _WRITE_LOCK:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            with self.path.open("a", encoding="utf-8", newline="\n") as stream:
                stream.write(lines)

    def stop(self, *, reason: str = "normal") -> None:
        if self.stopped:
            return
        self.write(
            "INFO",
            "application",
            (
                f"Application stopped reason={reason}"
                if self.owner
                else f"Interface detached reason={reason}"
            ),
            event="APPLICATION_STOPPED" if self.owner else "INTERFACE_DETACHED",
        )
        self.stopped = True
        if self.owner and os.environ.get(ACTIVE_LOG_ENV) == str(self.path):
            os.environ.pop(ACTIVE_LOG_ENV, None)
            os.environ.pop(ACTIVE_LOG_SURFACE_ENV, None)


def session_module(session_id: str) -> str:
    if not isinstance(session_id, str) or not re.fullmatch(r"[A-Za-z0-9_.-]{1,88}", session_id):
        raise ApplicationLogError("Invalid log session identifier")
    return f"session.{session_id}"


class ApplicationLogManager:
    """Create, append, inspect, and prune readable launch logs."""

    def __init__(
        self,
        project_dir: str | Path,
        *,
        data_root: str | Path | None = None,
        max_total_bytes: int = DEFAULT_MAX_TOTAL_BYTES,
    ) -> None:
        project = Path(project_dir).expanduser().resolve()
        state = (
            Path(data_root).expanduser().resolve()
            if data_root is not None
            else project / ".supermedicine"
        )
        self.project_dir = project
        self.log_dir = state / "logs"
        self.max_total_bytes = self._positive_int(max_total_bytes, "max_total_bytes")

    def start(
        self,
        *,
        surface: str,
        command: str | None = None,
        continuous: bool = True,
        attach_existing: bool = True,
    ) -> ApplicationLogSession:
        """Start one launch log or attach to a parent service log."""

        normalized_surface = normalize_surface(surface)
        self.log_dir.mkdir(parents=True, exist_ok=True)
        existing = self._active_path() if attach_existing else None
        if existing is not None:
            session = ApplicationLogSession(
                existing,
                normalized_surface,
                self.max_total_bytes,
                owner=False,
            )
            session.write(
                "INFO",
                "application",
                "Interface attached to active service log",
                event="INTERFACE_ATTACHED",
            )
            return session

        suffix = ""
        if not continuous:
            suffix_value = "-".join(
                value
                for value in (
                    normalize_suffix(normalized_surface),
                    normalize_suffix(command),
                )
                if value
            )
            suffix = f"-{suffix_value}" if suffix_value else ""
        base_name = f"supermedicine-{local_log_timestamp()}{suffix}"
        path = self._reserve_path(base_name)
        os.environ[ACTIVE_LOG_ENV] = str(path)
        os.environ[ACTIVE_LOG_SURFACE_ENV] = normalized_surface
        session = ApplicationLogSession(
            path,
            normalized_surface,
            self.max_total_bytes,
            owner=True,
        )
        session.write(
            "INFO",
            "application",
            (
                "Application started "
                f"mode={'continuous' if continuous else 'one-shot'}"
                + (f" command={normalize_suffix(command)}" if command else "")
            ),
            event="APPLICATION_STARTED",
        )
        self.prune(exclude=path)
        return session

    def append(
        self,
        message: str,
        *,
        severity: str = "INFO",
        surface: str | None = None,
        module: str = "manual",
        receipt_only: bool = False,
    ) -> dict[str, Any]:
        active = self._active_path()
        created_session = False
        if active is None:
            session = self.start(
                surface=surface or "CLI",
                command="log-write",
                continuous=False,
                attach_existing=False,
            )
            active = session.path
            created_session = True
        else:
            session = ApplicationLogSession(
                active,
                normalize_surface(
                    surface or os.environ.get(ACTIVE_LOG_SURFACE_ENV) or "SERVICE"
                ),
                self.max_total_bytes,
                owner=False,
            )
        session.write(severity, module, message, surface=surface)
        if created_session:
            session.stop(reason="normal")
        if receipt_only:
            return {"file": active.name}
        return self.show(active.name)

    def _paths(self) -> builtins.list[Path]:
        def order(path: Path) -> tuple[int, str, int]:
            # Coarse file timestamps can tie within a burst of one-shot launches.
            base, _, number = path.stem.rpartition("-")
            if number.isdigit() and len(base) >= len("supermedicine-00000000-000000"):
                return path.stat().st_mtime_ns, base, int(number)
            return path.stat().st_mtime_ns, path.stem, 1

        return sorted(
            (self._safe_path(path.name) for path in self.log_dir.glob("supermedicine-*.log")
             if _SAFE_LOG_FILE.fullmatch(path.name) and path.is_file()),
            key=order,
            reverse=True,
        )

    def list(self, *, names_only: bool = False) -> builtins.list[dict[str, Any]]:
        if names_only:
            return [{"file": path.name} for path in self._paths()]
        reports: builtins.list[dict[str, Any]] = []
        active = self._active_path()
        for path in self._paths():
            recent: deque[tuple[int, str]] = deque(maxlen=1)
            count = self._scan_tail(path, None, recent)
            latest = self._entry(*recent[0]) if recent else {}
            stat = path.stat()
            reports.append(
                {
                    "file": path.name,
                    "path": redact_path_for_display(str(path)),
                    "created_at": datetime.fromtimestamp(
                        stat.st_ctime
                    ).astimezone().isoformat(timespec="seconds"),
                    "updated_at": datetime.fromtimestamp(
                        stat.st_mtime
                    ).astimezone().isoformat(timespec="seconds"),
                    "message": latest.get("message", ""),
                    "display": latest.get("display", ""),
                    "event": latest.get("event", ""),
                    "severity": latest.get("severity", "INFO"),
                    "surface": latest.get("surface", ""),
                    "entry_count": count,
                    "size_bytes": stat.st_size,
                    "active": path == active,
                }
            )
        return reports

    def show(self, file_name: str) -> dict[str, Any]:
        path = self._safe_path(file_name)
        if not path.is_file():
            raise ApplicationLogError(f"log not found: {file_name}")
        content = str(redact_sensitive(path.read_text(encoding="utf-8", errors="replace")))
        entries = []
        display = []
        for index, line in enumerate(content.splitlines(), 1):
            match = _match_line(line)
            if match is None:
                display.append(event_lines(line, "INFO", "LOG_LEGACY_ENTRY"))
            else:
                entry = _entry_data(index, match)
                display.append(entry["display"])
                entries.append(entry)
        return {
            "file": path.name,
            "path": redact_path_for_display(str(path)),
            "content": "\n".join(display),
            "entries": entries,
            "entry_count": len(entries),
            "size_bytes": path.stat().st_size,
        }

    def storage_info(
        self, *, file_name: str | None = None, session_id: str | None = None
    ) -> dict[str, Any]:
        current = self._safe_path(file_name) if file_name else self._active_path()
        if session_id is not None:
            if file_name:
                raise ApplicationLogError("Choose either file_name or session_id")
            module = session_module(session_id)
            current = next(
                (path for path in self._paths() if any(self._iter_entries(path, module))), None
            )
        elif current is None:
            current = next(iter(self._paths()), None)
        return self._storage_info(current)

    def _storage_info(self, current: Path | None) -> dict[str, Any]:
        return {
            "log_dir": redact_path_for_display(str(self.log_dir)),
            "current_file": (
                redact_path_for_display(str(current)) if current is not None else ""
            ),
            "current_log_file": (
                redact_path_for_display(str(current)) if current is not None else ""
            ),
            "max_total_bytes": self.max_total_bytes,
            "total_bytes": self.total_bytes(),
        }

    def list_entries(
        self, *, file_name: str | None = None, session_id: str | None = None
    ) -> builtins.list[dict[str, Any]]:
        if file_name and session_id is not None:
            raise ApplicationLogError("Choose either file_name or session_id")
        module = session_module(session_id) if session_id is not None else None
        paths = [self._safe_path(file_name)] if file_name else reversed(self._paths())
        return [entry for path in paths for entry in self._iter_entries(path, module)]

    def statistics_for_entries(
        self, entries: builtins.list[dict[str, Any]]
    ) -> dict[str, Any]:
        by_severity: dict[str, int] = {}
        by_surface: dict[str, int] = {}
        for entry in entries:
            severity = str(entry.get("severity") or "INFO")
            surface = str(entry.get("surface") or "SERVICE")
            by_severity[severity] = by_severity.get(severity, 0) + 1
            by_surface[surface] = by_surface.get(surface, 0) + 1
        return {
            "entry_count": len(entries),
            "by_severity": by_severity,
            "by_surface": by_surface,
        }

    def follow_snapshot(
        self,
        *,
        file_name: str | None = None,
        session_id: str | None = None,
        max_entries: int = 50,
        max_lines: int | None = None,
        **_: Any,
    ) -> dict[str, Any]:
        if file_name and session_id is not None:
            raise ApplicationLogError("Choose either file_name or session_id")
        module = session_module(session_id) if session_id is not None else None
        selected = file_name
        if module:
            paths = list(reversed(self._paths()))
        else:
            current = self._safe_path(file_name) if file_name else self._active_path()
            current = current or next(iter(self._paths()), None)
            paths = [current] if current else []
            selected = current.name if current else None
        limit = self._positive_int(max_entries, "max_entries")
        line_limit = self._positive_int(max_lines, "max_lines") if max_lines is not None else None
        recent: deque[tuple[int, str]] = deque(maxlen=limit)
        count = 0
        for path in paths:
            matched = self._scan_tail(path, module, recent)
            if matched:
                selected = path.name
                count += matched
        tail = [self._entry(index, raw) for index, raw in recent]
        lines = [str(entry.get("display", "")) for entry in tail]
        if line_limit is not None:
            lines = lines[-line_limit:]
        return {
            "mode": "follow_snapshot",
            "file": selected,
            "entry_count": count,
            "displayed_entry_count": len(tail),
            "max_entries": max_entries,
            "max_lines": max_lines,
            "entries": tail,
            "lines": lines,
            "displayed_line_count": len(lines),
            "storage": self._storage_info(self._safe_path(selected) if selected else None),
        }

    def total_bytes(self) -> int:
        if not self.log_dir.is_dir():
            return 0
        return sum(
            path.stat().st_size
            for path in self.log_dir.glob("supermedicine-*.log")
            if path.is_file() and _SAFE_LOG_FILE.fullmatch(path.name)
        )

    def prune(self, *, exclude: Path | None = None) -> builtins.list[str]:
        """Delete oldest completed logs until the configured total limit is met."""

        if not self.log_dir.is_dir():
            return []
        active = self._active_path()
        protected = {
            path.resolve()
            for path in (exclude, active)
            if path is not None
        }
        paths = sorted(
            (
                path
                for path in self.log_dir.glob("supermedicine-*.log")
                if path.is_file() and _SAFE_LOG_FILE.fullmatch(path.name)
            ),
            key=lambda item: item.stat().st_mtime,
        )
        total = sum(path.stat().st_size for path in paths)
        removed: builtins.list[str] = []
        for path in paths:
            if total <= self.max_total_bytes:
                break
            if path.resolve() in protected:
                continue
            size = path.stat().st_size
            path.unlink()
            total -= size
            removed.append(path.name)
        return removed

    def _active_path(self) -> Path | None:
        raw = os.environ.get(ACTIVE_LOG_ENV, "").strip()
        if not raw:
            return None
        candidate = Path(raw).expanduser().resolve()
        if candidate.parent != self.log_dir.resolve():
            return None
        if not _SAFE_LOG_FILE.fullmatch(candidate.name):
            return None
        return candidate if candidate.is_file() else None

    def _reserve_path(self, base_name: str) -> Path:
        # Concurrent one-shot processes can choose the same timestamp.
        index = 1
        while True:
            suffix = "" if index == 1 else f"-{index}"
            candidate = self.log_dir / f"{base_name}{suffix}.log"
            try:
                candidate.touch(exist_ok=False)
                return candidate
            except FileExistsError:
                index += 1

    def _safe_path(self, file_name: str) -> Path:
        if not _SAFE_LOG_FILE.fullmatch(str(file_name)):
            raise ApplicationLogError("file must be a safe SuperMedicine .log name")
        root = self.log_dir.resolve()
        path = root / str(file_name)
        if path.resolve() != path:
            raise ApplicationLogError("unsafe application log path")
        return path

    @staticmethod
    def _scan_tail(
        path: Path, module: str | None, recent: deque[tuple[int, str]],
    ) -> int:
        """Keep exact counts and physical line numbers without building every entry."""
        count = 0
        needle = f"[{module}]" if module else None
        try:
            stream = path.open(encoding="utf-8", errors="replace")
        except FileNotFoundError:
            return 0
        with stream:
            for index, raw in enumerate(stream, 1):
                if needle and needle not in raw:
                    continue
                match = _match_line(raw)
                if match and (not module or match["module"] == module):
                    count += 1
                    recent.append((index, raw))
        return count

    @staticmethod
    def _entry(index: int, raw: str) -> dict[str, Any]:
        line = str(redact_sensitive(raw.rstrip("\r\n")))
        match = _match_line(line)
        if match is None:
            raise ApplicationLogError("Invalid log line")
        return _entry_data(index, match)

    def _iter_entries(self, path: Path, module: str | None = None) -> Iterator[dict[str, Any]]:
        if path.is_file():
            with path.open(encoding="utf-8", errors="replace") as handle:
                yield from self._parse_entries((str(redact_sensitive(line)) for line in handle), module)

    @staticmethod
    def _parse_entries(lines: Iterable[str], module: str | None = None) -> Iterator[dict[str, Any]]:
        for index, raw in enumerate(lines, start=1):
            line = raw.rstrip("\r\n")
            match = _match_line(line)
            if match is None or (module and match["module"] != module):
                continue
            yield _entry_data(index, match)

    @staticmethod
    def _positive_int(value: Any, name: str) -> int:
        try:
            parsed = int(str(value))
        except (TypeError, ValueError, OverflowError) as exc:
            raise ApplicationLogError(f"{name} must be a positive integer") from exc
        if parsed <= 0:
            raise ApplicationLogError(f"{name} must be a positive integer")
        return parsed


class ReadableApplicationLogHandler(logging.Handler):
    """Logging handler that writes into the current readable launch log."""

    def __init__(self, session: ApplicationLogSession) -> None:
        super().__init__()
        self.session = session

    def emit(self, record: logging.LogRecord) -> None:
        try:
            message = self.format(record)
            self.session.write(
                record.levelno,
                record.name,
                message,
                surface=getattr(record, "surface", None),
                event=record_event(record),
            )
        except Exception:
            self.handleError(record)


class ApplicationEventLogAdapter:
    """Compatibility adapter that routes structured service events to one log."""

    def __init__(
        self,
        project_dir: str | Path,
        *,
        data_root: str | Path | None = None,
        surface: str = "SERVICE",
        max_total_bytes: int = DEFAULT_MAX_TOTAL_BYTES,
    ) -> None:
        self.manager = ApplicationLogManager(
            project_dir,
            data_root=data_root,
            max_total_bytes=max_total_bytes,
        )
        self.surface = normalize_surface(surface)

    def append(
        self,
        message: str,
        *,
        session_id: str | None = None,
        severity: str | None = None,
        source: str | None = None,
        module: str | None = None,
        category: str | None = None,
        **_: Any,
    ) -> dict[str, Any]:
        selected_module = (
            module
            or category
            or source
            or (session_module(session_id) if session_id else "event")
        )
        return self.manager.append(
            message,
            severity=_severity_name(severity),
            surface=self.surface,
            module=selected_module,
        )


__all__ = [
    "ACTIVE_LOG_ENV",
    "ACTIVE_LOG_SURFACE_ENV",
    "ApplicationLogError",
    "ApplicationLogManager",
    "ApplicationLogSession",
    "ApplicationEventLogAdapter",
    "DEFAULT_MAX_TOTAL_BYTES",
    "ReadableApplicationLogHandler",
    "format_readable_log_line",
    "local_log_timestamp",
    "normalize_suffix",
    "normalize_surface",
]
