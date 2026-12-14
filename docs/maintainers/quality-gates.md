# Quality Gates

Select the smallest gate that proves the change during development, then run
the complete applicable gate before release or a broad refactor. A historical
pass result is never evidence for the current tree.

## Documentation Gate

```powershell
python scripts\maintainers\check_docs.py
python scripts\maintainers\sync_release_metadata.py --check
python -m pytest tests/test_docs_contract.py -q
```

## Repository Hygiene and Release Docs

```powershell
python -m pytest tests/test_repository_policy.py tests/test_release.py -q
```

## Python Gate

```powershell
python -m pip install -e ".[dev]"
python -m ruff check --select=E,F,W --ignore=E501 .
python -m mypy core permission cli plugins agents adapters installer
python -m pytest tests/ -q --tb=short
```

## Architecture and Capability Contract

```powershell
python -m pytest tests/test_architecture.py tests/test_feature_manifest.py tests/test_runtime_capabilities.py -q
```

Feature IDs may be added but baseline IDs may not be removed. These tests protect
stable boundaries and runtime behavior without fixing private filenames, file
counts, function counts, or line counts.

## Optional Web Gate

```powershell
python -m pip install -e ".[dev,web]"
python -m pytest tests/test_web_artifacts.py tests/test_web_security.py -q
```

## Optional OpenTUI Gate

```powershell
npm ci
npm run opentui:smoke
npm run opentui:test:all
```

Python subprocess-mock tests do not prove the JavaScript runtime can launch.
Keep at least one real OpenTUI smoke check when changing TUI release behavior.

## Packaging Gate

Run the final release commands and clean-install the built Wheel before release
claims. Test the installed artifact from a separate working directory:

```powershell
python -m pytest -q
python -m mypy core permission cli plugins agents adapters installer
python -m ruff check --select=E,F,W --ignore=E501 .
python -m build
npm run opentui:smoke
python -m pip install <wheel> --target <clean-target>
python scripts/ci/smoke_wheel_install.py <clean-target>
```

The application EXE must pass `tui --dry-run`; GUI and Installer EXEs must pass
`--self-test`. For publication, the tag must already point to the verified
commit. An already published release is a no-op only when its assets match;
otherwise stop. Never move a version tag or overwrite a published asset.

## Evidence Workflow Gate

Use a synthetic one-page, text-bearing PDF in an isolated workspace. Verify
import status, page-numbered evidence in the answer, full text and error
visibility, and that a second workspace with no sources reports insufficient
evidence. A fixture model can verify the wiring, not scientific accuracy.

```powershell
python -m pytest tests/test_research_workflow.py -q
```

Generated wheels, build output, caches, and payload stages should stay outside
the tracked checkout or under ignored paths.
