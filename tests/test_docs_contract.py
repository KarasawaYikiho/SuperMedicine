from __future__ import annotations

import importlib.util
from pathlib import Path

import pytest


REPOSITORY_ROOT = Path(__file__).resolve().parents[1]


def _load(relative: str):
    path = REPOSITORY_ROOT / relative
    spec = importlib.util.spec_from_file_location(path.stem, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_repository_documentation_contract_is_valid() -> None:
    checker = _load("scripts/maintainers/check_docs.py")
    assert checker.check_docs() == []


def test_documentation_examples_are_checked_but_never_executed() -> None:
    checker = _load("scripts/maintainers/check_docs.py")
    errors: list[str] = []
    prose = checker._validate_blocks(
        "example.md", "# Guide\n```python\nraise SystemExit(1)\n# Heading\n```\n", errors
    )
    assert not errors and "Heading" not in prose
    checker._validate_blocks("adapters/demo.md", "```python\nif\n```\n", errors)
    assert len(errors) == 2
    assert "metadata" in errors[0] and "invalid python" in errors[1]


def test_release_metadata_mirrors_are_current() -> None:
    metadata = _load("scripts/maintainers/sync_release_metadata.py")
    stale = [
        path.relative_to(REPOSITORY_ROOT).as_posix()
        for path, desired in metadata.desired_files().items()
        if path.read_text(encoding="utf-8") != desired
    ]
    assert stale == []


@pytest.mark.parametrize(
    ("package", "tag", "native"),
    [("1.2.3", "v1.2.3", "1.2.3"), ("1.2.3b0", "Beta1.2.3", "1.2.3-beta.0")],
)
def test_native_mirror_changes_only_the_local_version(package, tag, native) -> None:
    metadata = _load("scripts/maintainers/sync_release_metadata.py")
    assert metadata.release_versions(package) == (tag, "1.2.3")
    before = metadata.native_mirrors(package)
    after = metadata.native_mirrors("1.2.4")
    assert {p.name for p in before} == {"Cargo.lock", "Cargo.toml"}
    for path, old in before.items():
        changed = [(a, b) for a, b in zip(old.splitlines(), after[path].splitlines()) if a != b]
        assert changed == [(f'version = "{native}"', 'version = "1.2.4"')]


def test_maintainer_gates_preserve_runtime_and_clean_wheel_contracts() -> None:
    quality_gates = (
        REPOSITORY_ROOT / "docs" / "maintainers" / "quality-gates.md"
    ).read_text(encoding="utf-8")
    feature_parity = (
        REPOSITORY_ROOT / "docs" / "maintainers" / "feature-parity.md"
    ).read_text(encoding="utf-8")

    assert "tests/test_runtime_capabilities.py" in quality_gates
    assert "tests/test_runtime_capabilities.py" in feature_parity
    assert "--no-deps" not in quality_gates
