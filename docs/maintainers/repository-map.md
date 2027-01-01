# Repository map

Start with the [entrypoint](entrypoints.md) that received the request. Use the tables below to find the code that owns the result.

## Rust application

| Path | Responsibility |
| --- | --- |
| `Cargo.toml`, `Cargo.lock`, `src/main.rs`, `src/cli.rs` | Native dependencies, launch and command dispatch |
| `src/desktop.rs`, `src/web/`, `src/terminal/` | Windows shell, HTTP API and Ratatui interface |
| `src/app.rs`, `src/app/` | Shared services, source selection and reader conversation checks |
| `src/library/`, `src/records/`, `src/journal.rs` | Papers, indexing, workspace records, activity and notes |
| `src/research/`, `src/online/` | Model access, run audit, checkpoints and online lookups |
| `src/tools/`, `src/analysis/`, `src/figure/`, `src/citation/` | Action contracts, validation and local computations |
| `src/artifacts/`, `src/install/` | Reviewed templates and managed installation |

## Shared browser and Python compatibility edition

| Path | Responsibility |
| --- | --- |
| `core/web/frontend/` | Shared desktop and browser assets, including the paper reader |
| `cli/`, `desktop/`, `core/web/`, `core/tui/` | Command facade, desktop lifecycle, FastAPI and OpenTUI |
| `core/services/`, `core/kernel/` | Application operations, runtime capabilities and task execution |
| `permission/`, `agents/` | Access checks, audit, role orchestration and recovery |
| `plugins/` | Harness, retrieval, standards, analysis and figures |
| `adapters/` | Standalone and host integrations, including packaged Markdown instructions |
| `installer/`, `install.json` | Component payloads, installation records and updates |

## Verification and distribution

| Path | Responsibility |
| --- | --- |
| `feature_manifest.json`, `tests/` | Product capabilities, behavioral tests and distribution checks |
| `pyproject.toml`, `scripts/maintainers/` | Package version, release metadata synchronization and documentation checks |
| `docs/manifest.yaml` | Document inventory, audiences and release requirements |
| `.github/workflows/`, `scripts/ci/` | Workflow orchestration, artifact checks and publication |

## Dependency direction

Clients call application services. The Python Kernel composes the permission engine, agents and plugin registry. Keep `permission/` and `agents/` independent of `core/`. Declare plugin actions in their manifests so clients can share the same contract.

Use `pyproject.toml` as the version authority. Keep workspace files, credentials, generated packages and caches outside the tracked source tree.

[System boundaries](../architecture/ARCHITECTURE.md) · [Feature contract](feature-parity.md) · [Quality gates](quality-gates.md)
