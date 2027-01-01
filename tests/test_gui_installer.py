"""UI and service contracts for the graphical installer. All data is synthetic."""

from __future__ import annotations

import json
import sys
import threading
import time
from pathlib import Path

import pytest

from installer import gui_installer as gui
from installer.component_installer import ComponentDef, InstallService


@pytest.fixture()
def setup(tmp_path, monkeypatch):
    source = tmp_path / "release"
    source.mkdir()
    manifest = source / "install.json"
    components = {}
    for key in ("cli", "gui", "web", "tui"):
        files = [f"{key}.txt"]
        (source / files[0]).write_text(key, encoding="utf-8")
        if key == "cli":
            files.append("install.json")
        components[key] = {
            "files": files,
            "default": True,
            "required": key == "cli",
            "dependencies": {"gui": ["cli", "web"], "cli": []}.get(key, ["cli"]),
        }
    manifest.write_text(
        json.dumps({"name": "supermedicine", "components": components}),
        encoding="utf-8",
    )
    monkeypatch.setattr(gui, "_find_install_json", lambda: manifest)
    return InstallService.from_manifest(manifest), tmp_path / "应用 目录"


def test_selection_honours_required_and_reverse_dependencies(setup):
    service, _ = setup
    assert gui._toggle(service.components, {"gui"}, "gui") == {"cli", "web", "gui"}
    assert gui._toggle(service.components, {"gui", "tui"}, "web") == {"cli", "tui"}
    assert gui._toggle(service.components, set(), "cli") == {"cli"}
    broken = {"cli": ComponentDef("cli", "", required=True, dependencies=("other",))}
    with pytest.raises(gui._SetupError):
        gui._toggle(broken, set(), "cli")
    with pytest.raises(gui._SetupError):
        gui._toggle(broken, set(), "other")


def test_preview_has_no_side_effects_and_summary_accounts_for_repeated_install(setup):
    service, target = setup
    plan = gui._install_plan(service, target, ("cli", "tui"))
    assert plan.count == 3 and str(target) in plan.confirmation
    assert not target.exists()
    result = gui._execute(plan, service)
    assert "已写入 3" in gui._summary(result)[1]
    assert "跳过 3" in gui._summary(gui._execute(plan, service))[1]
    assert not (target / "web.txt").exists()
    with pytest.raises(gui._SetupError, match="未清理"):
        gui._summary(
            {"status": "removed-with-residuals", "removed": [], "residuals": [{}]}
        )
    with pytest.raises(gui._SetupError):
        gui._summary({"status": "removed", "removed": []})


def test_install_and_removal_reject_ambiguous_destinations(setup, monkeypatch):
    service, target = setup
    source = service.source_root
    for dest in (
        Path(),
        Path(target.anchor),
        target / "..",
        source / "cli.txt",
        source,
        source / "data",
    ):
        with pytest.raises(gui._SetupError):
            gui._install_plan(service, dest, ("cli",))
    with pytest.raises(gui._SetupError):
        gui._install_plan(service, target, ())
    monkeypatch.setattr(gui.sys, "_MEIPASS", str(target.parent), raising=False)
    with pytest.raises(gui._SetupError):
        gui._install_plan(service, target, ("cli",))
    assert not target.exists()


@pytest.mark.skipif(sys.platform != "win32", reason="Windows 8.3 aliases")
def test_short_profile_name_preserves_install_identity(setup):
    import ctypes

    service, target = setup
    profile = target.parent / "Windows long profile"
    profile.mkdir()
    buffer = ctypes.create_unicode_buffer(32768)
    short = ctypes.WinDLL("kernel32").GetShortPathNameW
    short.argtypes = (ctypes.c_wchar_p, ctypes.c_wchar_p, ctypes.c_uint32)
    short.restype = ctypes.c_uint32
    assert 0 < short(str(profile), buffer, len(buffer)) < len(buffer)
    alias = Path(buffer.value)
    if "~" not in str(alias):
        pytest.skip("Short filename creation is disabled on this volume")
    destination = alias / "new" / target.name
    expected = profile.resolve() / "new" / target.name
    assert gui._destination(destination, service.source_root) == expected
    assert gui.main(["--install-dir", str(destination)]) == 0
    assert gui.main(["--install-dir", str(destination)]) == 0
    assert (expected / "cli.txt").read_bytes() == b"cli"
    assert gui.main(["--uninstall-dir", str(destination), "--yes"]) == 0
    assert not (expected / "cli.txt").exists()


def test_changed_root_resolution_is_refused_before_reading_record(setup, monkeypatch):
    service, target = setup
    gui._execute(gui._install_plan(service, target, ("cli",)), service)
    alias = target.parent / "alias"
    # Simulate a parent junction even on Windows hosts without link privileges.
    resolve = Path.resolve
    monkeypatch.setattr(Path, "resolve", lambda p: target if p == alias else resolve(p))
    assert gui.main(["--uninstall-dir", str(alias), "--yes"]) == 1
    assert gui.main(["--install-dir", str(alias)]) == 1
    assert (target / "cli.txt").read_bytes() == b"cli"


@pytest.mark.parametrize(
    "invalid",
    [
        {"name": "other"},
        {"install_dir": "elsewhere"},
        {"installed_components": []},
        {"installed_components": ["cli", "unknown"]},
        {"payload_files": ["cli.txt", {}]},
        {"payload_files": []},
    ],
)
def test_invalid_record_never_authorizes_uninstall(setup, invalid):
    service, target = setup
    gui._execute(gui._install_plan(service, target, ("cli",)), service)
    record = target / gui.INSTALL_RECORD_RELATIVE
    original = json.loads(record.read_text(encoding="utf-8"))
    record.write_text(json.dumps({**original, **invalid}), encoding="utf-8")
    assert gui.main(["--uninstall-dir", str(target), "--yes"]) == 1
    assert (target / "cli.txt").read_bytes() == b"cli"


def test_removal_requires_current_plan_and_preserves_non_program_files(setup):
    service, target = setup
    gui._execute(gui._install_plan(service, target, ("cli",)), service)
    first = gui._removal_plan(target)
    assert set(first.removal) == {"cli.txt", "install.json"}
    personal = [
        target / "workspaces" / "note",
        target / ".supermedicine" / "config.yaml",
        target / "mine",
    ]
    for path in personal:
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(b"keep")
    gui._execute(gui._install_plan(service, target, ("cli", "web")), service)
    with pytest.raises(gui._SetupError, match="变化"):
        gui._execute(first)
    assert (target / "cli.txt").is_file()
    new = gui._removal_plan(target)
    title, _ = gui._summary(gui._execute(new))
    assert title == "卸载完成"
    assert all(path.read_bytes() == b"keep" for path in personal)
    assert all(not (target / name).exists() for name in new.removal)


def test_no_display_keeps_cli_available_without_implying_consent(setup, monkeypatch):
    service, target = setup
    monkeypatch.setattr(gui, "_tkinter_available", False)
    assert gui.main([]) == 1
    assert gui.main(["--install-dir", str(target)]) == 0
    assert gui.main(["--uninstall-dir", str(target)]) == 2
    assert (target / "cli.txt").is_file()
    assert gui.main(["--uninstall-dir", str(target), "--yes"]) == 0


@pytest.fixture()
def root():
    if not gui._tkinter_available:
        pytest.skip("Tk is unavailable")
    try:
        window = gui.tk.Tk()
    except gui.tk.TclError:
        pytest.skip("No display is available")
    window.withdraw()
    try:
        yield window
    finally:
        window.destroy()


def _settle(root, app):
    end = time.monotonic() + 5
    while app._busy and time.monotonic() < end:
        root.update()
        time.sleep(0.01)
    assert not app._busy


def test_window_confirms_on_ui_thread_and_prevents_parallel_changes(
    setup, root, monkeypatch
):
    service, target = setup
    app = gui._InstallerGUI(root)
    main = threading.get_ident()
    dialogs = []
    auth = iter([False, True, False, True])

    def confirm(title, message, **kw):
        assert threading.get_ident() == main
        assert kw["default"] == "no" and kw["parent"] is root
        assert str(target) in message
        dialogs.append(title)
        return next(auth)

    def block(*args):
        assert threading.get_ident() != main
        assert wait.wait(timeout=3)
        return original(*args)

    wait = threading.Event()
    original = gui._install_plan
    monkeypatch.setattr(gui, "_install_plan", block)
    monkeypatch.setattr(gui.messagebox, "askyesno", confirm)
    monkeypatch.setattr(
        gui.messagebox, "showinfo", lambda title, *args, **kw: dialogs.append(title)
    )
    monkeypatch.setattr(
        gui.messagebox, "showerror", lambda *args, **kw: pytest.fail(str(args))
    )
    monkeypatch.setattr(gui.filedialog, "askdirectory", lambda **kw: str(target))
    try:
        app._browse()
        app._check_vars["web"].set(False)
        app._changed("web")
        assert app._selection == {"cli", "tui"}
        app._check_vars["gui"].set(True)
        app._changed("gui")
        assert app._selection == set(service.default_selection())
        app._install()
        app._install()
        app._remove()
        app._close()
        assert app._busy and all(c.instate(["disabled"]) for c in app._controls)
        wait.set()
        _settle(root, app)
        assert not target.exists() and len(dialogs) == 1
        app._install()
        _settle(root, app)
        assert (target / "gui.txt").is_file() and dialogs[-1] == "安装完成"
        app._remove()
        _settle(root, app)
        assert (target / "cli.txt").is_file()
        app._remove()
        _settle(root, app)
        assert not (target / "cli.txt").exists() and dialogs[-1] == "卸载完成"
    finally:
        wait.set()
        app._workers.shutdown()


def test_missing_source_and_failed_preview_do_not_enable_install(root, monkeypatch):
    monkeypatch.setattr(gui, "_find_install_json", lambda: None)
    errors = []
    monkeypatch.setattr(
        gui.messagebox, "showerror", lambda title, msg, **kw: errors.append(msg)
    )
    app = gui._InstallerGUI(root)
    try:
        assert app._install_btn.instate(["disabled"])
        app._path_var.set("invalid")
        app._remove()
        _settle(root, app)
        assert app._install_btn.instate(["disabled"])
        assert len(errors) == 1 and "路径" in errors[0]
    finally:
        app._workers.shutdown()
