from __future__ import annotations

import json
import re
import socket
import subprocess
import sys
from pathlib import Path


def test_desktop_paths_use_user_storage_not_bundle_root(tmp_path, monkeypatch):
    monkeypatch.delenv("SM_PROJECT_ROOT", raising=False)
    monkeypatch.delenv("SM_CONFIG", raising=False)
    if sys.platform == "win32":
        base = tmp_path / "Local App Data"
        monkeypatch.setenv("LOCALAPPDATA", str(base))
    elif sys.platform == "darwin":
        monkeypatch.setenv("HOME", str(tmp_path))
        base = tmp_path / "Library" / "Application Support"
    else:
        base = tmp_path / "share"
        monkeypatch.setenv("XDG_DATA_HOME", str(base))
    monkeypatch.setattr(sys, "_MEIPASS", str(tmp_path / "bundle"), raising=False)

    from core.web.desktop import desktop_paths

    paths = desktop_paths()
    assert paths.data_dir == base / "SuperMedicine"
    assert paths.log_dir == paths.data_dir / ".supermedicine" / "logs"
    assert not paths.data_dir.is_relative_to(Path(sys._MEIPASS))


def test_desktop_server_reserves_bound_loopback_socket():
    from core.web.desktop import reserve_loopback_socket

    reserved = reserve_loopback_socket()
    try:
        host, port = reserved.getsockname()
        assert host == "127.0.0.1"
        assert port > 0
        competitor = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        try:
            assert competitor.connect_ex((host, port)) != 0
        finally:
            competitor.close()
    finally:
        reserved.close()


def test_desktop_self_test_checks_backend_health_frontend_and_storage(tmp_path, monkeypatch):
    if sys.platform == "win32":
        monkeypatch.setenv("LOCALAPPDATA", str(tmp_path / "Desktop Data"))
    else:
        monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "desktop-data"))
    monkeypatch.chdir(tmp_path)

    from core.web.desktop import desktop_self_test

    report = desktop_self_test(timeout=10.0)
    assert report["ok"] is True, report
    assert report["checks"] == {
        "backend": True,
        "frontend": True,
        "health": True,
        "logs": True,
        "operations": True,
        "resources": True,
        "runtime": True,
        "user_data": True,
        "webview": True,
    }
    assert Path(report["paths"]["data_dir"]).is_dir()
    assert Path(report["paths"]["log_dir"]).is_dir()


def test_gui_entry_self_test_is_machine_readable_from_non_repo_directory(tmp_path):
    root = Path(__file__).resolve().parents[1]
    result = subprocess.run(
        [sys.executable, str(root / "gui_entry.py"), "--self-test"],
        cwd=tmp_path,
        text=True,
        capture_output=True,
        check=False,
    )
    assert result.returncode == 0, result.stderr
    payload = json.loads(result.stdout)
    assert payload["ok"] is True
    assert payload["checks"]["frontend"] is True


def test_gui_entry_self_test_can_write_a_report(tmp_path):
    root = Path(__file__).resolve().parents[1]
    report_path = tmp_path / "reports" / "gui.json"
    result = subprocess.run(
        [
            sys.executable,
            str(root / "gui_entry.py"),
            "--self-test",
            "--self-test-report",
            str(report_path),
        ],
        cwd=tmp_path,
        text=True,
        capture_output=True,
        check=False,
    )

    assert result.returncode == 0, result.stderr
    assert json.loads(report_path.read_text(encoding="utf-8"))["ok"] is True


def test_desktop_extra_and_gui_builder_install_desktop_and_web_extras(read_pyproject):
    root = Path(__file__).resolve().parents[1]
    extras = read_pyproject["project"]["optional-dependencies"]
    builder = root.joinpath("scripts/ci/build_gui_exe.py").read_text(encoding="utf-8")
    assert any(dep.startswith("pywebview==") for dep in extras["desktop"])
    assert any(dep.startswith("websockets>=") for dep in extras["web"])
    assert ".[desktop,web]" in builder
    assert '"websockets"' in builder


def test_frontend_all_buttons_are_wired_and_packaged_for_offline_access():
    frontend = Path(__file__).resolve().parents[1] / "core" / "web" / "frontend"
    html = frontend.joinpath("index.html").read_text(encoding="utf-8")
    javascript = frontend.joinpath("app.js").read_text(encoding="utf-8")
    styles = frontend.joinpath("style.css").read_text(encoding="utf-8")
    button_ids = {
        value
        for value in re.findall(r'id="([^"]+)"', html)
        if value.startswith("btn-")
        or value in {"hamburger-btn", "drawer-close-btn", "send-btn"}
    }
    required_buttons = {
        "hamburger-btn",
        "send-btn",
        "btn-add-workspace",
        "btn-search-papers",
        "btn-add-experience",
        "btn-scan-tools",
        "btn-start-experiment",
        "btn-refresh-dialog",
        "btn-add-llm",
        "btn-set-permission",
        "btn-write-log",
        "btn-generate-artifacts",
        "btn-run-all-diagnostics",
    }
    assert required_buttons <= button_ids
    assert not {button_id for button_id in button_ids if button_id not in javascript}
    assert html.count('data-tab="') == 12
    assert 'data-tab="settings"' in html
    assert 'id="tab-settings"' in html
    assert "https://fonts." not in html
    assert "prefers-reduced-motion" in styles


def test_desktop_backend_releases_executor_sqlite_handles_before_cleanup(tmp_path, monkeypatch):
    """Windows cannot remove the operation directory with an active SQLite handle."""
    import sqlite3

    import pytest

    from core.runtime_paths import RuntimePaths
    from core.web.desktop import DesktopServer, request_json
    from core.web.server import create_app

    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    connect = sqlite3.connect
    opened = []

    def tracked_connect(database, *args, **kwargs):
        connection = connect(database, *args, **kwargs)
        if Path(database) == paths.data_root / "data.db":
            opened.append(connection)
        return connection

    monkeypatch.setattr(sqlite3, "connect", tracked_connect)
    server = DesktopServer(create_app(paths=paths))
    try:
        server.start()
        request_json(
            f"{server.url}/api/v1/chat",
            method="POST",
            payload={"message": "desktop runtime self-test"},
        )
    finally:
        server.stop()
    assert not server._thread.is_alive()
    assert server.socket.fileno() == -1
    assert opened
    for connection in opened:
        with pytest.raises(sqlite3.ProgrammingError, match="closed database"):
            connection.execute("SELECT 1")
    # Can now perform the exact operation previously failing on Windows.
    (paths.data_root / "data.db").unlink()


def test_windowed_entrypoint_handles_absent_console_and_writes_report(tmp_path, monkeypatch):
    from desktop.__main__ import main

    report = tmp_path / "windowed" / "self-test.json"
    monkeypatch.setattr("core.web.desktop.desktop_self_test", lambda: {"ok": True})
    with monkeypatch.context() as windowed:
        windowed.setattr(sys, "stdout", None)
        windowed.setattr(sys, "stderr", None)
        assert main(["--self-test"]) == 0
        assert main(["--self-test", "--self-test-report", str(report)]) == 0
        assert main(["--invalid-option"]) == 2
        windowed.setattr("core.web.desktop.desktop_self_test", lambda: {"ok": False})
        assert main(["--self-test"]) == 1
    assert json.loads(report.read_text(encoding="utf-8")) == {"ok": True}


def test_desktop_stop_is_idempotent_even_without_asgi_startup(tmp_path):
    from core.runtime_paths import RuntimePaths
    from core.web.desktop import DesktopServer
    from core.web.server import create_app

    app = create_app(paths=RuntimePaths.resolve(project_root=tmp_path, environ={}))
    closed = []

    class StubKernel:
        def close(self):
            closed.append(True)

    app.state.runtime._instances["kernel"] = StubKernel()
    server = DesktopServer(app)
    server.stop()
    server.stop()
    assert closed == [True]
    assert server.socket.fileno() == -1


def test_backend_shutdown_failure_is_not_a_successful_self_test(monkeypatch):
    from core.web import desktop

    original_stop = desktop.DesktopServer.stop

    def failing_stop(server):
        original_stop(server)
        raise TimeoutError("backend did not stop")

    monkeypatch.setattr(desktop.DesktopServer, "stop", failing_stop)
    result = desktop.desktop_self_test()
    assert result["ok"] is False
    assert "backend did not stop" in result["error"]


def test_appearance_is_local_to_the_desktop_and_survives_port_changes(tmp_path):
    from fastapi.testclient import TestClient
    from core.runtime_paths import RuntimePaths
    from core.web.desktop import DesktopServer
    from core.web.server import create_app

    paths = RuntimePaths.resolve(project_root=tmp_path, environ={})
    path = "/api/v1/settings/appearance"
    data = {"mode": "system", "accent": "#3f10EE", "background": "", "opacity": 0,
            "image": "data:image/jpeg;base64,/9j/2Q==", "glass": True, "motion": False, "fold": True}
    headers = {"X-SuperMedicine": "1"}
    with TestClient(create_app(paths=paths)) as client:
        assert "data-desktop=" not in client.get("/").text
        assert client.get(path, headers=headers).status_code == 404
    for first in (True, False):
        server = DesktopServer(create_app(paths=paths))
        try:
            with TestClient(server.app, base_url=server.url) as client:
                assert 'data-desktop="true"' in client.get("/").text
                assert client.get(path).status_code == 403
                client.headers.update(headers)
                assert client.post(path, json=data, headers={"Origin": "https://example.invalid"}).status_code == 403
                assert client.get(path, headers={"Host": "other.invalid"}).status_code == 403
                if first:
                    assert client.get(path).json() == {}
                    assert client.post(path, json=data).status_code == 200
                assert client.get(path).json() == data
                for key, value in (("mode", "invalid"), ("image", "file:///test"), ("opacity", True),
                                   ("opacity", -1), ("image", "data:image/jpeg;base64,ZmFrZQ=="),
                                   ("unknown", "test"), ("glass", 1), ("motion", "true"), ("accent", "url(test)")):
                    assert client.post(path, json={**data, key: value}).status_code == 422
                assert client.post(path, json={**data, "image": "A" * 1_501_024}).status_code == 413
                if not first:
                    later = {**data, "opacity": 100}
                    assert client.post(path, json={k: v for k, v in later.items() if k != "image"}).is_success
                    assert client.get(path).json() == later
                    assert client.post(path, json={**later, "image": ""}).is_success
                    assert client.get(path).json()["image"] == ""
        finally:
            server.stop()
