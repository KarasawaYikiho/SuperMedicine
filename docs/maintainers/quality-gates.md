# Choosing a regression check

Reproduce the failing case in a disposable workspace. Use a synthetic document with known page boundaries and a second empty workspace to catch stale results or data crossing between projects.

| Change | First checks |
| --- | --- |
| Public feature or runtime | `tests/test_architecture.py`, `tests/test_feature_manifest.py`, `tests/test_runtime_capabilities.py` |
| Evidence and retrieval | `tests/test_research_workflow.py`, `tests/test_retrieval_integrity.py` |
| Web and reader | `tests/test_web_security.py`, `tests/test_web_artifacts.py`, `node tests/test_web_reader.mjs`, `node tests/test_web_workspace_views.mjs` |
| Installation | `tests/test_install_payload.py`, `tests/test_runtime_paths.py` |
| CI and publication | `tests/test_ci_workflows.py`, `tests/test_release.py`, `tests/test_release_publication.py`, `tests/test_dependency_contract.py` |
| Documentation | `tests/test_docs_contract.py` and `tests/test_repository_policy.py` |

## Source checks

Use the [development environment](../../CONTRIBUTING.md). Run focused tests first, then the suite on the revision under review.

```sh
python scripts/maintainers/check_docs.py
python scripts/maintainers/sync_release_metadata.py --check
python -m ruff check --select=E,F,W --ignore=E501 .
python -m mypy core permission cli plugins agents adapters installer
cargo fmt --all -- --check
cargo metadata --locked --format-version 1
python -m pytest tests -q --tb=short
git diff --check
```

## Terminal

Use the locked npm packages with Bun. Check dependency notices before exercising the renderer, keyboard, mouse, navigation and Python bridge.

```sh
npm ci --ignore-scripts --no-audit --no-fund
python scripts/ci/check_opentui_dependencies.py
npm run opentui:smoke
npm run opentui:test:all
python -m core.tui.opentui_runtime --interaction-matrix
```

## Distribution

1. In a clean checkout, `python -m build` creates the source distribution and builds the Wheel from it. Install the resulting Wheel with its dependencies into an empty target. Run `python scripts/ci/smoke_wheel_install.py TARGET` to verify imports and entrypoints away from the checkout.
2. Test the locked Rust targets. On the extracted executable, run `python scripts/ci/smoke_native.py --binary PATH` and `python scripts/ci/smoke_native_web.py --binary PATH`. These cover local state, permissions, recovery and model interactions with a loopback provider.
3. Check the [Windows archive](../architecture/release-architecture.md). Run the compatibility installer twice in a disposable directory, launch from another directory, then uninstall. Verify that user files survive.
4. Record interactive WebView2 checks separately with Windows and WebView2 versions. Check page navigation, file downloads, focus and cancellation.

Include the commit, platform, failures, skips and untested paths with the results. [Find the corresponding Actions jobs](ci-workflows.md).
