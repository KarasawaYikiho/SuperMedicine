# Quality checks

Use focused tests while editing. For a broad change, run the full applicable checks on the revision you intend to ship. Start with the [development environment](../../CONTRIBUTING.md).

## Native source and binary checks

Check formatting with `cargo fmt --all -- --check` and dependency resolution with `cargo metadata --locked --format-version 1`. Check the embedded scripts with `node --check` and run `python -m unittest discover -s tests -p test_native_contract.py` against in-memory SQLite databases.

For a separately authorized native candidate, run `python scripts/ci/smoke_native.py --binary PATH` against the supplied executable in an isolated environment. The smoke script does not build it. Verify the Rust suite, the exact version and dependency notices, then exercise import and duplicate detection, stale workspace writes, missing evidence, denied remote use, model changes, cancellation, restart, upgrade and removal. Record the Windows and WebView2 versions and verify downloads from both browser and desktop. Keep synthetic data separate from real workspaces.

Run `python scripts/ci/smoke_native_web.py --binary PATH` on the same trusted executable. It starts the native HTTP server and a simulated provider on ephemeral loopback ports. It checks each registered tool with its built-in example, stale note deletion, evidence withdrawal, model changes, incomplete output, checkpoint recovery, CLI audit records and workspace recreation. It uses a temporary database and makes no external model calls. The provider fixture tests the transport and review flow. Evaluate statistical accuracy and real provider behavior separately.

## Select a regression test

| Area | Tests |
| --- | --- |
| Documentation and distribution | `tests/test_docs_contract.py`, `tests/test_repository_policy.py`, `tests/test_release.py` |
| Shared runtime | `tests/test_architecture.py`, `tests/test_feature_manifest.py`, `tests/test_runtime_capabilities.py` |
| Evidence | `tests/test_research_workflow.py`, `tests/test_retrieval_integrity.py` |
| Web | `tests/test_web_artifacts.py`, `tests/test_web_security.py` |
| Installation | `tests/test_install_payload.py`, `tests/test_runtime_paths.py` |

Use a synthetic text-bearing PDF and a second, empty workspace. Check the cited page, missing evidence and error display. A fixture model verifies data flow, not scientific accuracy.

## Source gate

```sh
python scripts/maintainers/check_docs.py
python scripts/maintainers/sync_release_metadata.py --check
python -m ruff check --select=E,F,W --ignore=E501 .
python -m mypy core permission cli plugins agents adapters installer
python -m pytest tests -q --tb=short
git diff --check
```

## Terminal gate

With Bun available, exercise the real renderer. Python mocks and `tui --dry-run` alone cannot verify keyboard, mouse or cleanup behavior.

```sh
npm ci --ignore-scripts --no-audit --no-fund
python scripts/ci/check_opentui_dependencies.py
npm run opentui:smoke
npm run opentui:test:all
python -m core.tui.opentui_runtime --interaction-matrix
```

## Distribution gate

1. In a clean checkout, run `python -m build`. This should build the Wheel from the sdist.
2. Run `python -m pip install path/to/file.whl --target path/to/empty-target` with actual paths. Include dependencies.
3. Run `python scripts/ci/smoke_wheel_install.py path/to/empty-target`. Check that imports and commands work outside the source tree.
4. On Windows, verify the [four binaries and ZIP](../architecture/release-architecture.md). Install twice in a disposable directory, launch from a different directory and verify normal removal preserves user files.

Record the commit, platform, failed or skipped checks and what remains untested. Keep all generated files out of Git.
