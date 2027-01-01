"""Behavior tests for the shared PyInstaller build engine."""

from __future__ import annotations

from types import SimpleNamespace

from scripts.ci import _pyinstaller_builder as builder


def test_builder_does_not_install_project_when_required_modules_exist(
    tmp_path, monkeypatch
):
    (tmp_path / "entry.py").write_text("pass", encoding="utf-8")
    (tmp_path / "logo.ico").write_bytes(b"icon")
    (tmp_path / "pyproject.toml").write_text(
        '[project]\nversion = "1.0.0"\n', encoding="utf-8"
    )
    commands: list[list[str]] = []

    def fake_run(command, **_kwargs):
        commands.append(command)
        if "PyInstaller" in command:
            output = tmp_path / "dist" / "Demo.exe"
            output.parent.mkdir(parents=True, exist_ok=True)
            output.write_bytes(b"exe")
        return SimpleNamespace(returncode=0)

    monkeypatch.setattr(builder.subprocess, "run", fake_run)
    monkeypatch.setattr(builder.importlib.util, "find_spec", lambda _name: object())
    target = builder.PyInstallerTarget(
        entry_script="entry.py",
        output_name="Demo",
        data_items=(),
        hidden_imports=(),
        icon=tmp_path / "logo.ico",
        build_extras=".[desktop,web]",
        required_modules=("PyInstaller", "webview"),
    )

    assert builder.build_executable(tmp_path, target) == tmp_path / "dist" / "Demo.exe"
    assert not any("pip" in command for command in commands)


def test_add_data_places_single_file_at_its_declared_relative_path(tmp_path):
    (tmp_path / "install.json").write_text("{}", encoding="utf-8")

    args = builder._add_data_args(tmp_path, ("install.json",))

    assert args == [f"--add-data={tmp_path / 'install.json'}{builder._separator()}."]


def test_add_data_supports_an_explicit_bundle_destination(tmp_path):
    payload = tmp_path / "stage" / "release_payload"
    payload.mkdir(parents=True)

    args = builder._add_data_args(
        tmp_path, (("stage/release_payload", "release_payload"),)
    )

    assert args == [f"--add-data={payload}{builder._separator()}release_payload"]


def test_application_executable_preserves_console_mode(tmp_path, monkeypatch):
    from cli.facade import _FORWARDED_COMMAND_GROUPS

    captured = {}

    def fake_build(root, target):
        captured["root"] = root
        captured["target"] = target
        return None

    monkeypatch.setattr(builder, "build_executable", fake_build)
    builder.build_application(tmp_path)

    assert captured["root"] == tmp_path
    assert captured["target"].windowed is False
    assert ("node_modules", "node_modules") in captured["target"].data_items
    assert captured["target"].build_extras == ".[web]"
    assert set(captured["target"].required_modules) == {
        "fastapi",
        "uvicorn",
        "websockets",
    }
    assert set(captured["target"].collect_submodules) == {
        "fastapi",
        "uvicorn",
        "websockets",
    }
    assert set(_FORWARDED_COMMAND_GROUPS).issubset(
        captured["target"].hidden_imports
    )
    assert "core.web.server" in captured["target"].hidden_imports


def test_standalone_targets_include_web_and_only_declared_figure_references(monkeypatch):
    import json
    from pathlib import Path

    import pytest

    from scripts.ci import build_gui_exe as gui

    root = Path(__file__).resolve().parents[1]
    manifest = json.loads((root / "install.json").read_text(encoding="utf-8"))
    references = {
        name for name in manifest["components"]["cli"]["files"]
        if name.startswith("docs/references/figure/")
    }
    assert len(references) == 7
    frontend = {
        f"core/web/frontend/{name}"
        for name in (
            "index.html", "app.js", "style.css",
            "records.js", "records.css", "record-templates.json",
            "reader.js", "reader.css",
            "appearance.js",
            "context.js", "context.css",
        )
    }
    targets = []

    def capture(_root, target):
        targets.append(target)

    monkeypatch.setattr(builder, "build_executable", capture)
    monkeypatch.setattr(gui, "build_executable", capture)
    builder.build_application(root)
    with pytest.raises(SystemExit, match="did not produce"):
        gui.main()
    assert {target.output_name for target in targets} == {"SuperMedicine", "SuperMedicineGUI"}
    for target in targets:
        assert references | frontend <= set(target.required_files)
        assert all((root / name).is_file() for name in target.required_files)
        assert "core" in target.data_items
        docs = {name for name in target.data_items if isinstance(name, str) and name.startswith("docs")}
        assert docs == references
        # Exercise the real path translation without invoking PyInstaller.
        args = builder._add_data_args(root, tuple(sorted(docs)) + ("core",))
        for name in references:
            assert f"--add-data={root / name}{builder._separator()}{Path(name).parent}" in args
        assert f"--add-data={root / 'core'}{builder._separator()}core" in args


def test_missing_runtime_file_stops_before_dependency_install_or_build(tmp_path, monkeypatch):
    import pytest

    (tmp_path / "entry.py").write_text("pass", encoding="utf-8")

    def unexpected(*args, **kwargs):
        pytest.fail("No process should run with missing application resources")

    monkeypatch.setattr(builder.subprocess, "run", unexpected)
    for name in (
        "docs/references/figure/journal_specs.md",
        "core/web/frontend/app.js",
        "core/web/frontend/records.js",
        "core/web/frontend/reader.js",
        "core/web/frontend/appearance.js",
        "core/web/frontend/context.js",
        "core/web/frontend/reader.css",
        "core/web/frontend/context.css",
        "core/web/frontend/records.css",
        "core/web/frontend/record-templates.json",
    ):
        target = builder.PyInstallerTarget(
            entry_script="entry.py", output_name="Demo",
            data_items=(), hidden_imports=(), icon=tmp_path / "logo.ico",
            required_files=(name,),
        )
        with pytest.raises(SystemExit, match="runtime resource") as error:
            builder.build_executable(tmp_path, target)
        assert name in str(error.value)
    assert not (tmp_path / "dist").exists()


def test_packaged_application_gate_uses_clean_cwd_and_real_opentui_modes(
    tmp_path, monkeypatch
):
    output = tmp_path / "SuperMedicine.exe"
    output.write_bytes(b"exe")
    captured = {"commands": []}

    def fake_run(command, **kwargs):
        captured["commands"].append(command)
        captured["cwd"] = kwargs["cwd"]
        captured["env"] = kwargs["env"]
        if command[-1] == "--bridge-self-test":
            return SimpleNamespace(
                returncode=0,
                stdout='{"ok": true, "request": "ok", "cancel": "cancelled"}\n',
                stderr="",
            )
        return SimpleNamespace(
            returncode=0,
            stdout=(
                "SUPERMEDICINE_OPENTUI_NAV_OK route=workspace\n"
                "SUPERMEDICINE_OPENTUI_FULL_PAGE_OK route=dashboard\n"
            ),
            stderr="",
        )

    monkeypatch.setattr(builder.subprocess, "run", fake_run)

    builder.verify_application_executable(output)

    assert captured["commands"] == [
        [str(output), "--bridge-self-test"],
        [str(output), "--opentui-self-test"],
    ]
    assert captured["cwd"] != tmp_path
    assert captured["env"]["SM_CONFIG"].endswith("config.yaml")


def test_windows_version_info_comes_from_pyproject(tmp_path):
    (tmp_path / "pyproject.toml").write_text(
        '[project]\nversion = "1.2.3b4"\n', encoding="utf-8"
    )
    target = builder.PyInstallerTarget(
        entry_script="entry.py",
        output_name="Demo",
        data_items=(),
        hidden_imports=(),
        icon=tmp_path / "logo.ico",
    )

    version_file = builder._write_version_info(tmp_path, tmp_path / "build", target)

    source = version_file.read_text(encoding="utf-8")
    assert "filevers=(1, 2, 3, 4)" in source
    assert "ProductVersion', '1.2.3b4'" in source


def test_gui_build_waits_for_self_test_in_isolation_and_requires_true_report(
    tmp_path, monkeypatch
):
    import subprocess
    from pathlib import Path

    import pytest

    from scripts.ci import build_gui_exe as gui

    output = tmp_path / "SuperMedicineGUI.exe"
    monkeypatch.setattr(gui, "_REPO_ROOT", tmp_path)
    monkeypatch.setattr(gui, "build_executable", lambda *_: output)
    payload = '{"ok": true}'

    def run(command, **kwargs):
        assert command[:3] == [str(output), "--self-test", "--self-test-report"]
        cwd = Path(kwargs["cwd"])
        assert cwd != tmp_path and Path(command[3]).parent == cwd
        assert Path(kwargs["env"]["SM_PROJECT_ROOT"]) == cwd
        assert kwargs["timeout"] > 0
        Path(command[3]).write_text(payload, encoding="utf-8")
        return subprocess.CompletedProcess(command, 0)

    monkeypatch.setattr(gui.subprocess, "run", run)
    gui.main()
    payload = '{"ok": "false"}'
    with pytest.raises(SystemExit, match="GUI self-test failed"):
        gui.main()


def test_installer_build_waits_for_self_test_and_propagates_failure(tmp_path, monkeypatch):
    import subprocess
    from pathlib import Path

    import pytest

    from scripts.ci import build_installer_exe as installer

    output = tmp_path / "SuperMedicineInstaller.exe"
    monkeypatch.setattr(installer, "_REPO_ROOT", tmp_path)
    monkeypatch.setattr(installer, "build_installer_payload", lambda: None)
    monkeypatch.setattr(installer, "build_executable", lambda *_: output)

    def run(command, **kwargs):
        assert command == [str(output), "--self-test"]
        assert Path(kwargs["cwd"]) != tmp_path
        assert kwargs["timeout"] > 0 and kwargs["check"] is True
        raise subprocess.CalledProcessError(1, command)

    monkeypatch.setattr(installer.subprocess, "run", run)
    with pytest.raises(subprocess.CalledProcessError):
        installer.main()
    monkeypatch.setattr(installer, "build_executable", lambda *_: None)
    with pytest.raises(SystemExit, match="did not produce"):
        installer.main()
