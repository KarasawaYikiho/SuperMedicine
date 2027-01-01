# Contributing

Start from `master` on a focused branch. Describe the user-visible problem, add a regression test and change the smallest shared implementation that fixes it.

## Set up a checkout

Use Python 3.10–3.13. Create a virtual environment with `python -m venv .venv`, then activate it with `.venv\Scripts\Activate.ps1` in PowerShell or `source .venv/bin/activate` in a POSIX shell.

```sh
python -m pip install -e ".[dev]"
python -m pytest tests/test_docs_contract.py tests/test_repository_policy.py
```

For the compatibility terminal, use Node.js 26.4.0 or newer and Bun 1.3.14 or newer. CI uses Node.js 26 and Bun 1.5.0. Run these checks from the checkout.

```sh
npm ci --ignore-scripts --no-audit --no-fund
python scripts/ci/check_opentui_dependencies.py
npm run opentui:smoke
npm run opentui:test:all
python -m core.tui.opentui_runtime --interaction-matrix
```

## Updating dependencies

Keep `requirements.txt` aligned with the default Python dependencies in `pyproject.toml`. Retain the same Web constraints in the `web` and `dev` extras and check resolution on Python 3.10 through 3.13. For Actions, verify each release tag against its upstream commit and pin that full SHA in every workflow.

For an OpenTUI update, regenerate the npm lock with lifecycle scripts disabled. Check every platform tarball against the lock's integrity value, including the two Linux musl packages. Compare all upstream license, attribution and source files with `core/tui/notices/` and the inventory in `scripts/ci/check_opentui_dependencies.py`. Preserve their original text. Update the Python bridge metadata, user guides and [third-party notices](THIRD_PARTY_NOTICES.md) together. Run `python -m pytest tests/test_dependency_contract.py` and repeat the terminal checks above.

Before redistributing any native OpenTUI library, verify how recipients will obtain the corresponding source and relink a modified FFmpeg under the applicable LGPL terms. Record the exact sources, build scripts and relinking materials for that release. The automated notice check only compares files. It cannot confirm fulfillment of those distribution obligations.

## Choose the right layer

| Change | Where to start |
| --- | --- |
| A command, screen or route | [Entrypoints](docs/maintainers/entrypoints.md); put shared logic in services |
| Storage, permissions or retrieval | [Runtime](docs/architecture/runtime-pipeline.md); cover denial, failure and recovery |
| A public feature | [Feature contract](docs/maintainers/feature-parity.md); link runnable evidence |
| Packaging or installers | [Release layout](docs/architecture/release-architecture.md); test outside the checkout |
| Documentation | Register files in `docs/manifest.yaml`. Preserve adapter front matter and executable examples. |

## Before submitting

1. Run the applicable [quality checks](docs/maintainers/quality-gates.md). Keep both README entry pages aligned.
2. Review `git diff --check` and the staged file list. Exclude workspaces, local settings, credentials, logs and generated artifacts.
3. Explain how to reproduce the change, what you tested and what remains unverified. Use synthetic inputs.

For sensitive reports, follow the [security policy](SECURITY.md) instead of posting raw diagnostics.
