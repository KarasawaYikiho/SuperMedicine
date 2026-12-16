# Repository map

| Path | Responsibility |
| --- | --- |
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
