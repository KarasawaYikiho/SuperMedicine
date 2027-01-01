"""OpenTUI launcher compatibility surface."""

from __future__ import annotations

import argparse
import logging
import sys
from dataclasses import dataclass
from pathlib import Path

from core.runtime_paths import RuntimePaths
from core.tui.i18n import LABELS, t
from core.tui.opentui_runtime import (
    OpenTUIRuntimeError,
    launch_opentui_runtime,
    runtime_info,
)

logger = logging.getLogger(__name__)


@dataclass(frozen=True, slots=True)
class TUIStatus:
    """Machine-readable status for dry-run and launcher callers."""

    title: str
    message: str
    labels: dict[str, str]
    interactive: bool
    runtime_name: str = runtime_info().package
    runtime_version: str = runtime_info().version


def _project_root(project_root: Path | str | None) -> Path:
    if project_root is not None:
        return Path(project_root).expanduser().resolve()
    if getattr(sys, "frozen", False):
        return RuntimePaths.resolve().project_root
    return RuntimePaths.resolve_for_command().project_root


def launch_tui(
    *, dry_run: bool = False, project_root: Path | str | None = None
) -> TUIStatus:
    """Describe or launch the sole production TUI, OpenTUI."""

    root = _project_root(project_root)
    runtime = runtime_info()
    status = TUIStatus(
        title=t("app_title"),
        message=t("dry_run_status") if dry_run else t("welcome"),
        labels=dict(LABELS),
        interactive=not dry_run,
        runtime_name=runtime.package,
        runtime_version=runtime.version,
    )
    if dry_run:
        print(status.title)
        print(status.message)
        return status

    from core.logs.handler import (
        configure_tui_log_storage,
        stop_application_log_storage,
    )

    configure_tui_log_storage(root)
    reason = "normal"
    try:
        return_code = launch_opentui_runtime(project_root=root)
        if return_code:
            raise OpenTUIRuntimeError(f"OpenTUI 异常退出（退出码 {return_code}），请检查运行环境。")
    except OpenTUIRuntimeError as exc:
        reason = "error"
        logger.error("%s", exc, extra={"event": "TUI_RUNTIME_FAILED"})
        return TUIStatus(
            title=status.title,
            message=str(exc),
            labels=status.labels,
            interactive=False,
            runtime_name=runtime.package,
            runtime_version=runtime.version,
        )
    finally:
        stop_application_log_storage(reason=reason)
    return status


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="supermedicine tui", description=t("app_title")
    )
    parser.add_argument(
        "--dry-run", action="store_true", help="report OpenTUI readiness without launching"
    )
    return parser


def main(argv: list[str] | None = None) -> TUIStatus:
    args = build_parser().parse_args(argv)
    return launch_tui(dry_run=args.dry_run)


__all__ = ["TUIStatus", "build_parser", "launch_tui", "main"]
