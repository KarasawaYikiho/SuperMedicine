# CI Workflows

This reference defines workflow ownership, stable required-check names, and the
permission boundary for publication.

## Required Checks

Branch protection should depend on the stable `CI / Required Gate` and
`OpenTUI / Required Gate` summaries. Internal matrices may evolve without
changing those public check names.

## Workflow Ownership

| Workflow | Responsibility |
|---|---|
| `ci.yml` | Docs, static analysis, Python versions, platform smoke, Wheel smoke |
| `opentui.yml` | Real Bun/OpenTUI runtime smoke on Linux and Windows |
| `package-smoke.yml` | Non-publishing Windows source, executable, and archive smoke |
| `release.yml` | Explicit versioned release build, artifact verification, immutable publication |
| `nightly.yml` | Full 3-OS by Python 3.10-3.13 compatibility matrix |

Reusable workflows contain setup, test, and build orchestration only. Routine
CI on `master` validates changes without updating public releases. Publication
requires an explicit version tag and verifies the exact tagged source.

## Security and Cost Controls

All workflows default to `contents: read`, use explicit timeouts, and cancel
replaceable PR runs. Only publication receives write permission. A retry for
the same release may verify matching assets, but must not move the tag or
overwrite different archive/checksum bytes. Use distinct identifiers for
development builds. Clean-install smoke runs outside the source checkout.

Path-conditional required workflows must still start and return an explicit
successful no-op when their expensive work is irrelevant.
