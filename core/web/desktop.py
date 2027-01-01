"""Native desktop runtime for the shared SuperMedicine Web application."""

from __future__ import annotations

import importlib.resources
import importlib.util
import http.client
import json
import os
import socket
import sys
import threading
import time
from contextlib import ExitStack
from dataclasses import asdict, dataclass
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import Any


@dataclass(frozen=True, slots=True)
class DesktopPaths:
    data_dir: Path
    log_dir: Path


def desktop_paths() -> DesktopPaths:
    """Return persistent user-owned paths, never the frozen bundle directory."""
    from core.runtime_paths import RuntimePaths

    if sys.platform == "win32":
        base = Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData/Local")
    elif sys.platform == "darwin":
        base = Path.home() / "Library" / "Application Support"
    else:
        base = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
        if not base.is_absolute():
            base = Path.home() / ".local/share"
    paths = RuntimePaths.resolve(
        project_root=os.environ.get("SM_PROJECT_ROOT") or base / "SuperMedicine",
    )
    return DesktopPaths(data_dir=paths.project_root, log_dir=paths.data_root / "logs")


def ensure_desktop_paths(paths: DesktopPaths | None = None) -> DesktopPaths:
    selected = paths or desktop_paths()
    selected.data_dir.mkdir(parents=True, exist_ok=True)
    selected.log_dir.mkdir(parents=True, exist_ok=True)
    return selected


def frontend_directory() -> Path:
    """Resolve packaged frontend resources independently of the current directory."""
    resource = importlib.resources.files("core.web").joinpath("frontend")
    directory = Path(str(resource))
    required = (
        "index.html", "app.js", "style.css",
        "records.js", "records.css", "record-templates.json",
        "reader.js", "reader.css",
        "appearance.js",
        "context.js", "context.css",
    )
    if not directory.is_dir() or not all((directory / name).is_file() for name in required):
        raise FileNotFoundError(
            "SuperMedicine frontend resources are missing; reinstall the desktop package"
        )
    return directory


def reserve_loopback_socket(host: str = "127.0.0.1") -> socket.socket:
    """Bind and retain an ephemeral loopback socket to avoid port TOCTOU."""
    reserved = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    reserved.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    reserved.bind((host, 0))
    return reserved


def wait_for_url(url: str, *, timeout: float = 10.0) -> bytes:
    from urllib.parse import urlsplit

    parsed = urlsplit(url)
    if parsed.scheme != "http" or not parsed.hostname:
        raise ValueError(f"Desktop health URL must be loopback HTTP: {url}")
    host = parsed.hostname
    deadline = time.monotonic() + timeout
    last_error: Exception | None = None
    while time.monotonic() < deadline:
        connection: http.client.HTTPConnection | None = None
        try:
            connection = http.client.HTTPConnection(
                host, parsed.port, timeout=0.5
            )
            connection.request("GET", parsed.path or "/")
            response = connection.getresponse()
            if 200 <= response.status < 300:
                return response.read()
        except OSError as exc:
            last_error = exc
        finally:
            if connection is not None:
                connection.close()
        time.sleep(0.05)
    raise TimeoutError(f"Desktop backend did not become healthy at {url}: {last_error}")


def request_json(
    url: str,
    *,
    method: str = "GET",
    payload: dict[str, Any] | None = None,
    timeout: float = 5.0,
) -> Any:
    """Issue one loopback JSON request for packaged desktop verification."""
    from urllib.parse import urlsplit

    parsed = urlsplit(url)
    if parsed.scheme != "http" or parsed.hostname not in {"127.0.0.1", "localhost"}:
        raise ValueError("Desktop API verification requires loopback HTTP")
    encoded = (
        json.dumps(payload, ensure_ascii=False).encode("utf-8")
        if payload is not None
        else None
    )
    headers = {"Content-Type": "application/json"} if encoded is not None else {}
    connection = http.client.HTTPConnection(
        parsed.hostname, parsed.port, timeout=timeout
    )
    try:
        connection.request(method, parsed.path or "/", body=encoded, headers=headers)
        response = connection.getresponse()
        body = response.read()
        if not 200 <= response.status < 300:
            raise RuntimeError("Desktop API operation failed")
        return json.loads(body.decode("utf-8"))
    finally:
        connection.close()


class DesktopServer:
    """Run Uvicorn on one pre-bound socket and expose deterministic shutdown."""

    def __init__(self, app: Any, *, host: str = "127.0.0.1") -> None:
        self.app = app
        self.host = host
        self.socket = reserve_loopback_socket(host)
        self.port = int(self.socket.getsockname()[1])
        self.url = f"http://{host}:{self.port}"
        if host == "127.0.0.1" and getattr(getattr(app, "state", None), "paths", None):
            from core.web.appearance import register_desktop_appearance
            register_desktop_appearance(app, self.url)
        self._server: Any = None
        self._thread: threading.Thread | None = None
        self._stopped = False

    def start(self, *, timeout: float = 10.0) -> None:
        import uvicorn

        if self._stopped or self._thread is not None:
            raise RuntimeError("Desktop server can only be started once")
        config = uvicorn.Config(
            self.app, log_level="warning", access_log=False, log_config=None,
            # A closing WebView can reset idle HTTP sockets. On Windows the
            # proactor may miss connection_lost on that path and stall shutdown.
            loop="asyncio:SelectorEventLoop" if sys.platform == "win32" else "auto",
            lifespan="on", timeout_graceful_shutdown=3,
        )
        self._server = uvicorn.Server(config)
        self._thread = threading.Thread(
            target=self._server.run,
            kwargs={"sockets": [self.socket]},
            name="supermedicine-desktop-backend",
            daemon=True,
        )
        self._thread.start()
        wait_for_url(f"{self.url}/api/v1/health", timeout=timeout)

    def stop(self) -> None:
        """Drain Uvicorn before releasing SQLite handles or removing app data."""
        if self._stopped:
            return
        try:
            if self._server is not None:
                self._server.should_exit = True
            if self._thread is not None and self._thread.ident is not None:
                self._thread.join(timeout=5.0)
                if self._thread.is_alive():
                    raise TimeoutError("Desktop backend did not stop within five seconds")
            # A startup failure can bypass ASGI shutdown. WebRuntime.close is
            # idempotent; use it as a backstop only after the thread has exited.
            runtime = getattr(getattr(self.app, "state", None), "runtime", None)
            if runtime is not None:
                runtime.close()
            self._stopped = True
        finally:
            self.socket.close()


def webview_diagnostics() -> dict[str, Any]:
    available = importlib.util.find_spec("webview") is not None
    details: dict[str, Any] = {
        "available": available,
        "backend": "edgechromium" if sys.platform == "win32" else "platform-default",
    }
    if not available:
        details["action"] = "Install SuperMedicine with the desktop extra: pip install .[desktop,web]"
    elif sys.platform == "win32":
        details["action"] = (
            "If the window cannot open, install Microsoft Edge WebView2 Runtime "
            "from the official Microsoft installer."
        )
    return details


def desktop_self_test(*, timeout: float = 10.0) -> dict[str, Any]:
    """Exercise packaged resources and a real ephemeral backend without opening a window."""
    paths = ensure_desktop_paths()
    checks = {
        "backend": False,
        "frontend": False,
        "health": False,
        "logs": paths.log_dir.is_dir(),
        "operations": False,
        "resources": False,
        "runtime": False,
        "user_data": paths.data_dir.is_dir(),
        "webview": bool(webview_diagnostics()["available"]),
    }
    error = ""
    try:
        with ExitStack() as resources:
            frontend = frontend_directory()
            checks["resources"] = True
            from core.runtime_paths import RuntimePaths
            from core.web.server import create_app

            operation_root = resources.enter_context(
                TemporaryDirectory(prefix="supermedicine-desktop-operations-")
            )
            operation_paths = RuntimePaths.resolve(
                project_root=operation_root,
                source_root=Path(__file__).resolve().parents[2],
                environ={},
            )
            server = DesktopServer(create_app(paths=operation_paths))
            # ExitStack is LIFO: finish the server before TemporaryDirectory.cleanup,
            # including on startup errors and failed checks.
            resources.callback(server.stop)
            server.start(timeout=timeout)
            checks["backend"] = True
            health = json.loads(
                wait_for_url(f"{server.url}/api/v1/health", timeout=timeout).decode("utf-8")
            )
            checks["health"] = health.get("status") == "ok"
            page = wait_for_url(f"{server.url}/", timeout=timeout).decode("utf-8")
            checks["frontend"] = "SuperMedicine" in page and frontend.is_dir()
            workspace_id = "desktop-self-test"
            created = request_json(
                f"{server.url}/api/v1/workspaces",
                method="POST",
                payload={"id": workspace_id, "name": "Desktop self-test"},
            )
            listed = request_json(f"{server.url}/api/v1/workspaces")
            request_json(
                f"{server.url}/api/v1/workspaces/{workspace_id}",
                method="DELETE",
                payload={"confirm": workspace_id},
            )
            remaining = request_json(f"{server.url}/api/v1/workspaces")
            checks["operations"] = (
                created.get("id") == workspace_id
                and any(item.get("id") == workspace_id for item in listed)
                and not any(item.get("id") == workspace_id for item in remaining)
            )
            chat = request_json(
                f"{server.url}/api/v1/chat",
                method="POST",
                payload={"message": "desktop runtime self-test"},
            )
            chat_error = chat.get("error") if isinstance(chat, dict) else None
            # An isolated project has no model credentials. A controlled failure
            # proves dispatch reached the model; arbitrary failures are not a pass.
            checks["runtime"] = (
                chat.get("status") == "llm_configuration_error"
                and isinstance(chat_error, dict)
                and chat_error.get("code") == "llm_configuration_error"
            ) or (chat.get("status") == "success" and bool(chat.get("output")))
    except Exception as exc:  # report every self-test failure in one stable payload
        error = str(exc) or type(exc).__name__
    report: dict[str, Any] = {
        "ok": not error and all(checks.values()),
        "checks": checks,
        "paths": {name: str(value) for name, value in asdict(paths).items()},
        "webview": webview_diagnostics(),
    }
    if error:
        report["error"] = error
    return report


def launch_desktop(*, timeout: float = 15.0) -> None:
    """Start the shared backend, verify health, then open the native window."""
    paths = ensure_desktop_paths()
    from core.runtime_paths import RuntimePaths
    runtime_paths = RuntimePaths.resolve(project_root=paths.data_dir)
    from core.logs.handler import (
        configure_application_log_storage,
        install_log_report_streams,
        stop_application_log_storage,
    )
    from core.web.server import create_app

    session = configure_application_log_storage(
        paths.data_dir,
        data_root=runtime_paths.data_root,
        surface="GUI",
        continuous=True,
    )
    install_log_report_streams(paths.data_dir, session=session, surface="GUI")
    reason = "error"
    try:
        with ExitStack() as resources:
            server = DesktopServer(create_app(paths=runtime_paths))
            resources.callback(server.stop)
            server.start(timeout=timeout)
            try:
                import webview
            except ImportError as exc:
                raise RuntimeError(webview_diagnostics()["action"]) from exc
            webview.create_window("SuperMedicine", server.url, min_size=(960, 640))
            try:
                webview.start(gui="edgechromium" if sys.platform == "win32" else None)
            except Exception as exc:
                reason = "error"
                action = webview_diagnostics().get("action", "Check the desktop runtime")
                raise RuntimeError(f"Unable to start the desktop WebView: {exc}. {action}") from exc
        reason = "normal"
    finally:
        stop_application_log_storage(reason=reason)
