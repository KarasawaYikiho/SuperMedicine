# System boundaries

The Rust application and Python compatibility edition serve the same browser assets from `core/web/frontend/`. The document's `data-runtime` marker selects the client API. Each runtime owns its server, permissions and data. A failed request stays with the selected runtime.

## Native boundaries

```text
Windows WebView ─┐
Browser ─────────┴─ Axum ─┐
Ratatui ──────────────────┼─ App ─┬─ Library
Clap ─────────────────────┘       ├─ Research
                                  └─ Built-in tools
```

The Windows shell uses Tao and Wry. Its WebView connects to the same embedded application that `web` serves on IPv4 loopback. The server checks the request authority, origin, fetch context and API header. These checks limit browser requests. Other local processes can also construct valid requests.

The native data directory contains two SQLite stores.

| Store | Responsibility |
| --- | --- |
| `library.sqlite3` | Workspace identity, original papers, pages, search index, notes and study records |
| `research.sqlite3` | Model profiles, run audit and recovery checkpoints |

A workspace has a public ID and a distinct instance ID. Recreating a workspace changes its instance ID, so an old tab cannot edit its replacement. Study record updates and deletions also check a revision inside the write transaction. The schema migration adds record storage atomically.

Both editions use the same study record catalog and JSON format. The compatibility browser exchanges records as files. The native app can also save them in a workspace. File references remain text, and records stay outside evidence retrieval and model prompts. Native analysis tools accept structured parameters. Static templates contain instructions or data and cannot launch scripts.

## Compatibility runtime

```text
Desktop ── managed server ─┐
Browser ── FastAPI ───────┤
OpenTUI ── Bun ↔ Python ──┼─ Services ─┬─ Workspace operations
CLI ────── facade ────────┘            └─ Kernel ── Plugins, models and roles
```

The terminal renderer communicates over an authenticated NDJSON bridge. The desktop starts its local server before opening the window. Each client delegates permission checks and task execution to the application. Python caches imported plugin modules for the process lifetime. Restart after changing a plugin or one of its imports.

## Ownership

| Layer | Responsibility |
| --- | --- |
| Desktop, Web, terminal and CLI | Collect arguments, present results and signal cancellation |
| Application services | Resolve workspace identity, validate inputs and prepare operations |
| Native Research and Python Kernel | Enforce the [execution sequence](runtime-pipeline.md) for their respective runtimes |
| Plugins and built-in tools | Validate action parameters, compute results and report missing dependencies |
| Platform adapters | Supply role context and dispatch through an attached host when available |

## State and trust

- **Workspace selection.** Pass the workspace explicitly to scripts. A selection in another window grants no access. The compatibility edition keeps workspace files under `workspaces/<id>` and local state under `.supermedicine/`. [Migration](../guides/INSTALL.md#native) reads the old project and builds a separate native library.
- **Permissions.** Python's `PermissionEngine.check()` evaluates protected operations. Full access still runs with the current operating system account's permissions.
- **Model access.** Local indexing keeps retrieval on the machine. A remote model may receive the question and excerpts under the applicable authorization. The native runtime checks the current profile before sending them.
- **Credentials.** On Windows the native store binds saved keys to the current user with DPAPI and to the provider, endpoint, API format and revision. If decryption fails, replace or clear the key before dispatch. Restrict access to databases, configuration and backups on every platform.

[Data management](../guides/WEB.md) · [Release layout](release-architecture.md) · [Security](../../SECURITY.md)
