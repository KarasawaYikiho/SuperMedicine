from __future__ import annotations

import json

import pytest

from core import __version__
from core.runtime_paths import RuntimePaths


def test_source_paths_use_source_root_and_keep_spaces(tmp_path):
    source_root = tmp_path / "source tree with spaces"

    paths = RuntimePaths.resolve(source_root=source_root, environ={})

    assert paths.project_root == source_root.resolve()
    assert paths.data_root == source_root.resolve() / ".supermedicine"
    assert paths.resource_root == source_root.resolve()
    assert paths.executable_root == source_root.resolve()


def test_explicit_project_root_overrides_environment_and_install_evidence(tmp_path):
    explicit = tmp_path / "explicit project"
    environment = tmp_path / "environment project"
    installed = tmp_path / "installed project"
    installed.mkdir()
    record = installed / ".supermedicine" / "install-record.json"
    record.parent.mkdir(parents=True)
    record.write_text(json.dumps({"install_dir": str(installed)}), encoding="utf-8")

    paths = RuntimePaths.resolve(
        explicit,
        source_root=tmp_path / "source",
        install_record=record,
        environ={"SM_PROJECT_ROOT": str(environment)},
    )

    assert paths.project_root == explicit.resolve()


def test_explicit_config_path_precedes_environment_and_owns_runtime_state(tmp_path):
    explicit = tmp_path / "explicit-state" / "config.yaml"
    environment = tmp_path / "environment-state" / "config.yaml"

    paths = RuntimePaths.resolve(
        project_root=tmp_path / "project",
        config_path=explicit,
        environ={"SM_CONFIG": str(environment)},
    )

    assert paths.config_path == explicit.resolve()
    assert paths.data_root == explicit.parent.resolve()


def test_sm_config_precedes_project_fallback_and_owns_runtime_state(tmp_path):
    override = tmp_path / "external-state" / "config.yaml"
    project = tmp_path / "project"

    paths = RuntimePaths.resolve(
        project_root=project,
        environ={"SM_CONFIG": str(override)},
    )

    assert paths.project_root == project.resolve()
    assert paths.config_path == override.resolve()
    assert paths.data_root == override.parent.resolve()


def test_environment_overrides_install_record(tmp_path):
    environment = tmp_path / "environment project"
    installed = tmp_path / "installed project"
    installed.mkdir()
    record = installed / ".supermedicine" / "install-record.json"
    record.parent.mkdir(parents=True)
    record.write_text(json.dumps({"install_dir": str(installed)}), encoding="utf-8")

    paths = RuntimePaths.resolve(
        source_root=tmp_path / "source",
        install_record=record,
        environ={"SM_PROJECT_ROOT": str(environment)},
    )

    assert paths.project_root == environment.resolve()


def test_valid_install_record_precedes_config_directory(tmp_path):
    installed = tmp_path / "recorded install"
    installed.mkdir()
    configured = tmp_path / "configured install"
    record = tmp_path / "record location" / "install-record.json"
    record.parent.mkdir()
    record.write_text(json.dumps({"install_dir": str(installed)}), encoding="utf-8")
    config = configured / ".supermedicine" / "config.yaml"
    config.parent.mkdir(parents=True)
    config.write_text("project_name: supermedicine\n", encoding="utf-8")

    paths = RuntimePaths.resolve(
        source_root=tmp_path / "source",
        install_record=record,
        config_path=config,
        environ={},
    )

    assert paths.project_root == installed.resolve()


def test_invalid_install_record_falls_back_to_config_directory(tmp_path):
    configured = tmp_path / "configured install"
    record = tmp_path / "invalid record.json"
    record.write_text("{}", encoding="utf-8")
    config = configured / ".supermedicine" / "config.yaml"
    config.parent.mkdir(parents=True)
    config.write_text("project_name: supermedicine\n", encoding="utf-8")

    paths = RuntimePaths.resolve(
        source_root=tmp_path / "source",
        install_record=record,
        config_path=config,
        environ={},
    )

    assert paths.project_root == configured.resolve()


def test_stale_install_record_falls_back_to_config_directory(tmp_path):
    missing = tmp_path / "removed install"
    configured = tmp_path / "configured install"
    record = tmp_path / "stale record.json"
    record.write_text(json.dumps({"install_dir": str(missing)}), encoding="utf-8")
    config = configured / ".supermedicine" / "config.yaml"
    config.parent.mkdir(parents=True)
    config.write_text("project_name: supermedicine\n", encoding="utf-8")

    paths = RuntimePaths.resolve(
        source_root=tmp_path / "source",
        install_record=record,
        config_path=config,
        environ={},
    )

    assert paths.project_root == configured.resolve()


def test_relative_install_record_value_never_depends_on_cwd(tmp_path, monkeypatch):
    configured = tmp_path / "configured install"
    random_cwd = tmp_path / "random cwd"
    random_cwd.mkdir()
    (random_cwd / "relative install").mkdir()
    record = tmp_path / "relative record.json"
    record.write_text(json.dumps({"install_dir": "relative install"}), encoding="utf-8")
    config = configured / ".supermedicine" / "config.yaml"
    config.parent.mkdir(parents=True)
    config.write_text("project_name: supermedicine\n", encoding="utf-8")
    monkeypatch.chdir(random_cwd)

    paths = RuntimePaths.resolve(
        source_root=tmp_path / "source",
        install_record=record,
        config_path=config,
        environ={},
    )

    assert paths.project_root == configured.resolve()


def test_install_record_pointing_to_file_falls_back_to_config_directory(tmp_path):
    not_a_directory = tmp_path / "SuperMedicine.exe"
    not_a_directory.write_bytes(b"exe")
    configured = tmp_path / "configured install"
    record = tmp_path / "file record.json"
    record.write_text(
        json.dumps({"install_dir": str(not_a_directory)}), encoding="utf-8"
    )
    config = configured / ".supermedicine" / "config.yaml"
    config.parent.mkdir(parents=True)
    config.write_text("project_name: supermedicine\n", encoding="utf-8")

    paths = RuntimePaths.resolve(
        source_root=tmp_path / "source",
        install_record=record,
        config_path=config,
        environ={},
    )

    assert paths.project_root == configured.resolve()


def test_source_executable_root_uses_explicit_nested_entry(tmp_path):
    source_root = tmp_path / "source"
    entry = source_root / "bin" / "launch.py"
    entry.parent.mkdir(parents=True)
    entry.touch()

    from_file = RuntimePaths.resolve(
        source_root=source_root, executable=entry, environ={}
    )
    from_directory = RuntimePaths.resolve(
        source_root=source_root, executable=entry.parent, environ={}
    )

    assert from_file.executable_root == entry.parent.resolve()
    assert from_directory.executable_root == entry.parent.resolve()


def test_frozen_resources_are_read_only_and_data_never_uses_meipass(tmp_path):
    bundle = tmp_path / "read only bundle"
    executable = tmp_path / "Program Files" / "SuperMedicineGUI.exe"
    local_app_data = tmp_path / "Local App Data"
    bundle.mkdir()
    bundle.chmod(0o555)

    paths = RuntimePaths.resolve(
        frozen=True,
        bundle_root=bundle,
        executable=executable,
        platform="win32",
        environ={"LOCALAPPDATA": str(local_app_data)},
    )

    assert paths.resource_root == bundle.resolve()
    assert paths.executable_root == executable.parent.resolve()
    assert paths.project_root == (local_app_data / "SuperMedicine").resolve()
    assert paths.data_root == paths.project_root / ".supermedicine"
    assert bundle.resolve() not in paths.data_root.parents


def test_windows_gui_default_can_be_overridden(tmp_path):
    override = tmp_path / "portable data"

    paths = RuntimePaths.resolve(
        override,
        frozen=True,
        bundle_root=tmp_path / "bundle",
        executable=tmp_path / "SuperMedicineGUI.exe",
        platform="win32",
        environ={"LOCALAPPDATA": str(tmp_path / "LocalAppData")},
    )

    assert paths.project_root == override.resolve()
    assert paths.data_root == override.resolve() / ".supermedicine"


def test_installed_cli_and_gui_share_a_custom_install_without_inheriting_other_projects(tmp_path):
    root = tmp_path / "Custom directory"
    record = root / ".supermedicine/install-record.json"
    record.parent.mkdir(parents=True)
    record.write_text(json.dumps({"install_dir": str(root)}), encoding="utf-8")
    options = dict(frozen=True, platform="win32", environ={"LOCALAPPDATA": str(tmp_path)})
    cli = root / "dist/SuperMedicine.exe"
    assert RuntimePaths.resolve(executable=cli, **options).project_root == root
    assert RuntimePaths.resolve(executable=root / "SuperMedicineGUI.exe", **options).project_root == root
    for invalid in (b"\xff", json.dumps({"install_dir": str(tmp_path)}).encode()):
        record.write_bytes(invalid)
        assert RuntimePaths.resolve(executable=cli, **options).project_root == tmp_path / "SuperMedicine"


def test_windows_gui_without_localappdata_uses_user_profile_fallback(tmp_path):
    profile = tmp_path / "Windows User"

    paths = RuntimePaths.resolve(
        frozen=True,
        bundle_root=tmp_path / "bundle",
        executable=tmp_path / "SuperMedicineGUI.exe",
        platform="win32",
        environ={"USERPROFILE": str(profile)},
    )

    assert paths.project_root == (
        profile / "AppData" / "Local" / "SuperMedicine"
    ).resolve()


@pytest.mark.parametrize("version", [__version__, "0.5.0b0"], ids=["current", "legacy-beta"])
def test_wheel_uses_writable_user_data_and_keeps_packaged_resources(tmp_path, version):
    package_root = tmp_path / "install-target"
    (package_root / f"supermedicine-{version}.dist-info").mkdir(parents=True)
    data_home = tmp_path / "xdg-data"
    paths = RuntimePaths.resolve(
        source_root=package_root,
        platform="linux",
        frozen=False,
        environ={"XDG_DATA_HOME": str(data_home)},
    )
    assert paths.resource_root == package_root
    assert paths.project_root == data_home / "SuperMedicine"
    assert paths.data_root != package_root / ".supermedicine"
    assert not package_root.joinpath(".supermedicine").exists()


def test_packaged_paths_allow_explicit_writable_root_and_ignore_relative_xdg(tmp_path):
    package_root = tmp_path / "install-target"
    (package_root / f"supermedicine-{__version__}.dist-info").mkdir(parents=True)
    home = tmp_path / "home"
    first = RuntimePaths.resolve(
        source_root=package_root,
        platform="linux",
        environ={"HOME": str(home), "XDG_DATA_HOME": "relative"},
    )
    assert first.project_root == home / ".local" / "share" / "SuperMedicine"
    second = RuntimePaths.resolve(
        source_root=package_root,
        platform="linux",
        environ={"SM_PROJECT_ROOT": str(tmp_path / "portable")},
    )
    assert second.project_root == tmp_path / "portable"
