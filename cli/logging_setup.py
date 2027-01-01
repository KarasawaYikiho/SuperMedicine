"""CLI logging infrastructure — secret-redacting formatter and configuration."""

from __future__ import annotations

import json
import logging
import sys
from pathlib import Path
from typing import Any

from permission.redaction import redact_sensitive

logger = logging.getLogger(__name__)


def _configure_stdio_errors() -> None:
    """Keep argparse/help output writable on narrow Windows stdio encodings."""

    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure is None:
            continue
        try:
            reconfigure(errors="backslashreplace")
        except (AttributeError, TypeError, ValueError):
            continue


def _log_json(value: object) -> None:
    """Log JSON output after recursively redacting secret-looking values."""
    logger.info(json.dumps(redact_sensitive(value), ensure_ascii=False, indent=2), extra={"data_output": True})


try:
    from core.logs.formatting import EventFormatter as _RedactingFormatter
except ModuleNotFoundError as exc:
    # Minimal extracted installers can run the bootstrap CLI without core.logs.
    if exc.name not in {"core.logs", "core.logs.formatting"}:
        raise

    class _RedactingFormatter(logging.Formatter):  # type: ignore[no-redef]
        def format(self, record: logging.LogRecord) -> str:
            body = str(redact_sensitive(record.getMessage()))
            if getattr(record, "data_output", False):
                return body
            level = "WARN" if record.levelno == logging.WARNING else record.levelname
            return "\n".join(f"[{level}]CLI_BOOTSTRAP: {line}" for line in body.splitlines())


def _console_message(record: logging.LogRecord) -> bool:
    """Keep background diagnostics in the launch log unless requested."""
    return (
        record.levelno >= logging.WARNING
        or record.name == "cli"
        or record.name.startswith("cli.")
        or bool(getattr(record, "data_output", False))
    )


def _configure_cli_logging(
    project_dir: str | Path = ".",
    *,
    command: str = "command",
    continuous: bool = False,
    surface: str = "CLI",
    verbose: bool = False,
) -> Any:
    """Configure readable launch logging while retaining CLI console output."""

    handler = logging.StreamHandler()
    handler.setFormatter(_RedactingFormatter("%(message)s"))
    if surface == "CLI" and not verbose:
        handler.addFilter(_console_message)
    handler._supermedicine_cli_console = True  # type: ignore[attr-defined]
    root = logging.getLogger()
    root.setLevel(logging.INFO)
    root.addHandler(handler)
    try:
        from core.logs.handler import configure_application_log_storage
    except ModuleNotFoundError as exc:
        if exc.name not in {"core.logs", "core.logs.handler"}:
            raise
        return None

    return configure_application_log_storage(
        project_dir,
        surface=surface,
        command=command,
        continuous=continuous,
        keep_console=True,
    )
