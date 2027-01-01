# Repository map

| Path | Responsibility |
| --- | --- |
| `Cargo.toml`, `Cargo.lock`, `src/` | Native application, dependencies and embedded resources |
| `src/web/`, `src/desktop.rs`, `src/terminal/` | Native HTTP, Windows and terminal surfaces. Both Web runtimes share `core/web/frontend/` |
| `src/library/`, `src/research/` | Separate library and research schemas, retrieval, model policy and run records |
| `src/tools/`, `src/analysis/`, `src/figure/`, `src/citation/` | Built-in tools and domain validation |
| `cli/`, `desktop/` | Public command and desktop entrypoints |
| `core/` | Application services, Kernel, configuration, LLM routing, persistence, workspaces, Web and terminal UI |
| `permission/` | Enforcement, operation guards and audit records |
| `plugins/` | Harness, retrieval, standards, citation, statistics, tools and figures |
| `agents/` | Orchestration, internal roles and checkpoints |
| `adapters/` | Standalone and optional platform integrations; Markdown includes runtime inputs |
| `installer/`, `install.json` | Component selection, ownership records, copying and updates |
| `scripts/ci/`, `.github/workflows/` | Build, verify and publish |
| `scripts/maintainers/`, `docs/manifest.yaml` | Version mirrors and documentation checks |
| `tests/` | Behavioral, architecture and distribution contracts |

## Dependency direction

Public [entrypoints](entrypoints.md) call services. The Kernel composes permissions, agents and the plugin registry; `permission/` and `agents/` must not depend on `core/`. Declare actions in plugin manifests rather than duplicating dispatch in each client.

`pyproject.toml` is the version authority. Workspaces, credentials, generated payloads and caches are not source files. [Architecture](../architecture/ARCHITECTURE.md)
