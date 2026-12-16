# Contributing

Start from `master` on a focused branch. Describe the user-visible problem, add a regression test and change the smallest shared implementation that fixes it.

## Set up a checkout

Use Python 3.10–3.13. Create a virtual environment with `python -m venv .venv`, then activate it with `.venv\Scripts\Activate.ps1` in PowerShell or `source .venv/bin/activate` in a POSIX shell.

```sh
python -m pip install -e ".[dev]"
python -m pytest tests/test_docs_contract.py tests/test_repository_policy.py
```

For terminal work, install Bun and run `npm ci` in the checkout. Confirm the pinned runtime with `npm run opentui:smoke`.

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
