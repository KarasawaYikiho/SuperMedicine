# GitHub Actions

Start with the run's commit SHA and event. For pull requests, check both branch-protection summaries, `CI / Required Gate` and `OpenTUI / Required Gate`. Each depends on every job in its workflow.

| Workflow | When it runs | Coverage |
| --- | --- | --- |
| `ci.yml` | Pull requests and pushes to `master` or `main`, manual runs | Documentation, native source and Web checks, Ruff, mypy, Linux Python 3.10–3.13, Windows and macOS Python 3.12, clean Wheel installation |
| `opentui.yml` | Same events as CI | Bun renderer, input and navigation, Python bridge and dependency notices on Linux and Windows |
| `nightly.yml` | 18:17 UTC daily or manually | All 12 Python and OS combinations, OpenTUI on three platforms, documentation and source distribution checks |
| `package-smoke.yml` | Pull requests that touch packaging inputs, pushes to `main` or manual runs | Windows programs, installer lifecycle and ZIP validation |
| `release.yml` | Successful `master` push CI, new Beta tags or manual runs | [Version, artifact and publication checks](../architecture/release-architecture.md) |

The Python and OpenTUI matrices each call a shared workflow. Package Smoke and Release use the same Windows workflow. A push to `master` goes through Release verification once CI succeeds. This avoids a second Windows package for the same push.

## Release triggers

| Event | Result |
| --- | --- |
| Successful CI for a push to this repository's `master` | Verify the upstream SHA. Reuse its Python results and run Windows packaging. |
| Manual run with `dry_run` enabled, the default | Verify the selected commit and run Python tests alongside Windows builds. |
| New `BetaX.Y.Z` tag, or manual run on the matching tag with `dry_run` disabled | Require version, tag, tests and archive verification to pass before publishing. |

Tag deletion and forced updates cannot publish. The automatic preview has read access. Only `publish-release` receives `contents: write`, and its API token is scoped to the publication step.

## Diagnose a failure

1. Open the first failed job for the affected SHA. Inspect matrix entries before retrying.
2. For version errors, compare `pyproject.toml`, the generated mirrors and the matching changelog heading. For artifact errors, compare the source SHA, artifact IDs and verification report.
3. Retry a transient failure against the original revision. If the source must change, prepare a new revision. Leave published tags and assets intact.

[Local checks](quality-gates.md) · [Release layout](../architecture/release-architecture.md)
