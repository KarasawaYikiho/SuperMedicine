# Contributing to SuperMedicine

Start with a small example that reproduces the problem. Use synthetic papers, records and credentials. For a security issue, follow the [reporting procedure](SECURITY.md).

## Prepare a checkout

Check `git status --short --branch` and review staged changes before editing. For Python, create a virtual environment with `python -m venv .venv` and activate it. CI covers Python 3.10 through 3.13.

```sh
python -m pip install -e ".[dev]"
python -m pytest tests/test_docs_contract.py tests/test_repository_policy.py
```

The native app uses the dependencies in `Cargo.lock`. The compatibility terminal needs Node.js 26.4.0 or later and Bun 1.3.14 or later. Follow the [terminal checks](docs/maintainers/quality-gates.md#terminal) to install and verify the locked packages.

## Make a change

| Area | What to check |
| --- | --- |
| A command, screen or route | Trace its [entrypoints](docs/maintainers/entrypoints.md) to the shared service. Include a failing case in the regression test. |
| Workspace or model access | Check access denial, workspace changes and recovery in the [runtime pipeline](docs/architecture/runtime-pipeline.md). |
| A public capability | Preserve existing IDs and connect each new claim to [executable evidence](docs/maintainers/feature-parity.md). |
| A guide or adapter | Register the page in `docs/manifest.yaml`. Keep both home pages aligned and retain adapter metadata. |
| Installation or packaging | Check the [distribution layout](docs/architecture/release-architecture.md) outside the source tree. |

## Update dependencies

Keep `requirements.txt` in sync with the default Python dependencies and match Web constraints in the `web` and `dev` extras. Pin each external Action to the same verified upstream commit across workflows.

For OpenTUI, regenerate the lockfile with lifecycle scripts disabled. Check tarball integrity for every platform, including Linux musl. Compare upstream licenses and attribution files with `core/tui/notices/`, then update the dependency checker, bridge metadata and [relinking instructions](THIRD_PARTY_NOTICES.md). Verify that the Windows ZIP includes the matching sources and build scripts.

## Submit for review

Run the relevant [checks](docs/maintainers/quality-gates.md), review `git diff --check` and inspect the staged file list. Keep personal workspaces, build products, logs and credentials out of the patch. Include the original symptom, reproduction steps, observed result and any remaining test gaps.
