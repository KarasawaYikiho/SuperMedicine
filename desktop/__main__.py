#!/usr/bin/env python3
"""SuperMedicine native desktop launcher."""

from __future__ import annotations

import json
import multiprocessing
import sys
from pathlib import Path


sys.path.insert(0, str(Path(__file__).resolve().parents[1]))


def _error(message: str, event: str = "DESKTOP_STARTUP_FAILED") -> None:
    # PyInstaller --windowed deliberately leaves both standard streams unset.
    if sys.stderr is not None:
        from core.logs.formatting import event_lines
        sys.stderr.write(event_lines(message, "ERROR", event) + "\n")


def _startup_error() -> None:
    """A windowed executable has no console to report backend failures."""
    message = "SuperMedicine 无法启动。请检查安装文件和数据目录写入权限。"
    if sys.platform == "win32":
        message += " 请确认已安装 Microsoft Edge WebView2 Runtime。"
        if sys.stderr is None:
            import ctypes

            ctypes.windll.user32.MessageBoxW(None, message, "SuperMedicine", 0x10)
            return
    _error(message)


def main(argv: list[str] | None = None) -> int:
    """Run desktop self-test or launch the native pywebview application."""
    multiprocessing.freeze_support()
    args = list(sys.argv[1:] if argv is None else argv)
    from core.web.desktop import desktop_self_test, launch_desktop

    if args:
        if args == ["--self-test"]:
            report_path = None
        elif len(args) == 3 and args[:2] == ["--self-test", "--self-test-report"]:
            report_path = Path(args[2]).expanduser()
        else:
            _error("用法：python -m desktop [--self-test [--self-test-report PATH]]", "DESKTOP_INVALID_ARGUMENTS")
            return 2
        try:
            report = desktop_self_test()
            serialized = json.dumps(report, ensure_ascii=False)
            if report_path is not None:
                report_path.parent.mkdir(parents=True, exist_ok=True)
                report_path.write_text(serialized + "\n", encoding="utf-8")
            elif sys.stdout is not None:
                sys.stdout.write(serialized)
        except Exception:
            _error("桌面自检失败，请检查安装文件和报告目录。", "DESKTOP_SELF_TEST_FAILED")
            return 1
        return 0 if report["ok"] else 1
    try:
        launch_desktop()
    except KeyboardInterrupt:
        return 0
    except Exception:
        _startup_error()
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
