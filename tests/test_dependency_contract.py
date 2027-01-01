"""Dependency and notice checks that do not install packages or run a build."""

from __future__ import annotations

import base64
import json
import re
import shutil
from pathlib import Path

import pytest

from scripts.ci.check_opentui_dependencies import NOTICE_FILES, NOTICES, check_dependencies
from tests.ci_workflow_contract import load_workflow, workflow_sources


ROOT = Path(__file__).resolve().parents[1]
MANIFEST = json.loads((ROOT / "package.json").read_bytes())
PACKAGES = json.loads((ROOT / "package-lock.json").read_bytes())["packages"]


def test_python_web_requirements_are_identical_across_install_modes(read_pyproject):
    project = read_pyproject["project"]
    requirements = (ROOT / "requirements.txt").read_text(encoding="utf-8").splitlines()
    assert sorted(requirements) == sorted(project["dependencies"])
    extras = project["optional-dependencies"]
    web = set(extras["web"])
    assert {item.partition(">=")[0] for item in web} == {"fastapi", "uvicorn", "websockets"}
    assert web <= set(requirements) and web <= set(extras["dev"])
    assert all(re.fullmatch(r"[a-z]+>=\d+\.\d+\.\d+,<\d+", dep) for dep in web)


def test_opentui_lock_covers_all_platforms_and_original_notices(read_pyproject):
    core = PACKAGES["node_modules/@opentui/core"]
    version = MANIFEST["dependencies"]["@opentui/core"]
    assert re.fullmatch(r"\d+\.\d+\.\d+", version)
    assert core["version"] == version and core["license"] == "MIT"
    assert MANIFEST["engines"] == core["engines"]
    for field in ("name", "license", "dependencies", "engines"):
        assert PACKAGES[""][field] == MANIFEST[field]
    binaries = {
        f"@opentui/core-{os_name}-{arch}{suffix}"
        for arch in ("arm64", "x64")
        for os_name in ("darwin", "linux", "win32")
        for suffix in (("", "-musl") if os_name == "linux" else ("",))
    }
    assert core["optionalDependencies"] == dict.fromkeys(binaries, version)
    names = {path.removeprefix("node_modules/") for path in PACKAGES if path}
    assert names == binaries | {"@opentui/core"} | (set(NOTICES) - {"opentui"})
    for name in names:
        entry = PACKAGES[f"node_modules/{name}"]
        assert entry["resolved"].startswith(f"https://registry.npmjs.org/{name}/-/")
        algorithm, digest = entry["integrity"].split("-", 1)
        assert algorithm == "sha512" and len(base64.b64decode(digest, validate=True)) == 64
        if name in binaries:
            assert entry["optional"] and entry["version"] == version
            assert entry["license"] == "MIT AND LGPL-2.1-or-later"
    assert "tui/notices/*/*" in read_pyproject["tool"]["setuptools"]["package-data"]["core"]
    assert "include core/tui/notices/*/*" in (ROOT / "MANIFEST.in").read_text(encoding="utf-8")
    assert all((ROOT / name).is_file() and (ROOT / name).stat().st_size for name in NOTICE_FILES)
    notices = (ROOT / "THIRD_PARTY_NOTICES.md").read_text(encoding="utf-8")
    assert all(key in notices for key in ("LGPL-2.1-or-later", "FFMPEG-SOURCE.md", "LICENSE-FFMPEG"))


def test_ci_pins_the_same_actions_and_checks_every_npm_install():
    actions = {}
    bun_versions = set()
    node_versions = set()
    for filename in workflow_sources():
        for job in load_workflow(filename)["jobs"].values():
            for step in [job, *job.get("steps", [])]:
                use = step.get("uses", "")
                if use and not use.startswith("./"):
                    name, _, revision = use.partition("@")
                    assert re.fullmatch(r"[0-9a-f]{40}", revision), use
                    assert actions.setdefault(name, revision) == revision
                    if name == "actions/setup-node":
                        node_versions.add(step["with"]["node-version"])
                    if name == "oven-sh/setup-bun":
                        bun_versions.add(step["with"]["bun-version"])
                command = step.get("run", "")
                if "npm ci " in command:
                    assert "--ignore-scripts" in command
                    assert command.index("npm ci ") < command.index("check_opentui_dependencies.py")
    assert len(bun_versions) == 1
    installed = tuple(map(int, bun_versions.pop().split(".")))
    minimum = tuple(map(int, MANIFEST["engines"]["bun"].removeprefix(">=").split(".")))
    assert installed >= minimum
    assert node_versions == {MANIFEST["engines"]["node"] + " <27"}


@pytest.mark.parametrize("wheel", [False, True])
def test_notice_check_rejects_missing_or_modified_files(tmp_path, wheel):
    destination = tmp_path / "core/tui" if wheel else tmp_path
    destination.mkdir(parents=True, exist_ok=True)
    for name in ("package.json", "package-lock.json", "LICENSE"):
        shutil.copyfile(ROOT / name, destination / name)
    shutil.copytree(ROOT / "core/tui/notices", tmp_path / "core/tui/notices")
    for relative, metadata in PACKAGES.items():
        if not relative:
            continue
        name = relative.removeprefix("node_modules/")
        if name.startswith("@opentui/core-") and name != "@opentui/core-win32-x64":
            continue
        folder = destination / relative
        group = "opentui" if name.startswith("@opentui/") else name
        shutil.copytree(ROOT / "core/tui/notices" / group, folder)
        (folder / "package.json").write_text(json.dumps({"name": name, **metadata}), encoding="utf-8")
        if group == "opentui":
            (folder / "index.bun.js").write_bytes(b"fixture")
            (folder / "opentui.dll").write_bytes(b"fixture")
    check_dependencies(tmp_path, wheel=wheel)
    notice = tmp_path / "core/tui/notices/opentui/LICENSE-FFMPEG"
    notice.write_bytes(b"truncated")
    with pytest.raises(ValueError, match="notice differs"):
        check_dependencies(tmp_path, wheel=wheel)
    notice.unlink()
    with pytest.raises(ValueError, match="LICENSE-FFMPEG"):
        check_dependencies(tmp_path, wheel=wheel)
