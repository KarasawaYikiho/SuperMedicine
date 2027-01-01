"""Shared text format for the console, application logs and report previews."""

from __future__ import annotations

import logging
import re
from copy import copy
from typing import Any

from permission.redaction import redact_sensitive

_ESCAPES = re.compile(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))")
_CONTROLS = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]")
_SEPARATORS = re.compile(r"[^A-Z0-9]+")


def text_level(level: str | int) -> str:
    if isinstance(level, int):
        level = logging.getLevelName(level)
    name = str(level).strip().upper()
    if name == "WARNING":
        return "WARN"
    return name if name in {"INFO", "DEBUG", "WARN", "ERROR", "CRITICAL", "SUCCESS"} else "INFO"


def event_code(module: str, action: str = "") -> str:
    """Use only the source and code path, never message content, as the event ID."""
    if module == "manual" or module.startswith("session."):
        return "LOG_MANUAL_ENTRY"
    source = str(redact_sensitive(module)).removeprefix("core.")
    name = _SEPARATORS.sub("_", f"{source}_{action}".upper()).strip("_")[:96].rstrip("_")
    if not name or not name[0].isalpha():
        return "APPLICATION_EVENT"
    return name if "_" in name else name + "_EVENT"


def record_event(record: logging.LogRecord) -> str:
    event = getattr(record, "event", None)
    if isinstance(event, str) and re.fullmatch(r"[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+", event):
        return event[:96].rstrip("_")
    return event_code(record.name, record.funcName or "")


def clean_log_text(message: Any) -> str:
    stripped = _CONTROLS.sub("", _ESCAPES.sub("", str(message)))
    return str(redact_sensitive(stripped.replace("\r\n", "\n").replace("\r", "\n")))


def event_lines(message: Any, level: str | int, event: str) -> str:
    prefix = f"[{text_level(level)}]{event_code(event)}: "
    return "\n".join(prefix + line for line in (clean_log_text(message).splitlines() or [""]))


class EventFormatter(logging.Formatter):
    """Keep machine-readable command output separate from diagnostic text."""

    def format(self, record: logging.LogRecord) -> str:
        # Formatting a copy also keeps exception text out of the shared record.
        clone = copy(record)
        if getattr(clone, "data_output", False):
            return str(redact_sensitive(clone.getMessage()))
        message = logging.Formatter().format(clone)
        return event_lines(message, clone.levelno, record_event(clone))


def configure_console() -> None:
    handler = logging.StreamHandler()
    handler.setFormatter(EventFormatter())
    logging.basicConfig(level=logging.INFO, handlers=[handler])
