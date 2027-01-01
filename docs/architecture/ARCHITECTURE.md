# System boundaries

The Rust and compatibility editions have independent stores. Each edition shares application services across its surfaces. A window selection never authorizes a CLI operation. The shared frontend reads its runtime marker from the served document. It does not probe for a second server or send fallback requests to one.

## Native boundaries

The Rust 2024 application embeds a shared study record catalog. Version 2 of the library schema adds workspace-owned records in an atomic migration. File references remain text. Neither the evidence index nor the model receives these records. Updates and deletions check the revision and workspace instance inside the write transaction. The compatibility browser uses the same form and exchanges records as JSON files.

```text
Windows (Wry) ─┐
Browser ───────┴─ Axum ───┐
Ratatui ───────────────────┼─ App ─┬─ Library → SQLite originals, pages, postings
Clap ──────────────────────┘       ├─ Research → policy, evidence, model, audit
                                   └─ Typed tools → analysis, citations, figures
```

The native program embeds its UI and only listens on IPv4 loopback. It checks the authority, browser origin, fetch context and an explicit API header. These checks protect the browser boundary. They do not authenticate other processes running as the same user. Workspace operations also check an instance ID inside the transaction. An ID reused after deletion receives a new instance. Legacy import is an explicit read-only operation against the old project.

The application retrieves evidence locally before model dispatch. Remote consent is tied to the current profile. Retrieval and the audit store are required for an answer. Single-agent mode is the default. The optional four-role flow records attempts and checkpoints. On Windows, native credentials use user-scoped DPAPI bound to the provider, URL, API format and revision. Unreadable credentials disable dispatch until replaced or cleared. File permissions remain necessary for the local databases, external configuration and backups. The native tool catalog accepts structured parameters and does not launch a script interpreter.

## Compatibility runtime

```text
Desktop → local Web server  ┐
Browser → FastAPI routes    ├→ application services → workspace operations
Terminal → Bun ↔ Python     │                      ↘ Kernel → plugins / model / roles
CLI → command facade        ┘                           ↕
                                                policy · audit · sessions
```

## Ownership

| Layer | Owns | Must not do |
| --- | --- | --- |
| CLI, Web, OpenTUI, desktop | Arguments, forms, focus, streaming and cancellation | Open a second task lifecycle or decide permissions from prompt text |
| Application services | Validation, scope, import, summaries and command preparation | Execute an unreviewed workspace script |
| Kernel | Required capabilities, task routing, providers and checkpoints | Embed page-specific behavior |
| Plugins | Declared actions, typed inputs and result details | Hide unavailable dependencies behind demo output |
| Adapters | Optional external bridges and role context | Imply native platform dispatch without a runtime |

## State and trust

- `workspaces/<id>` holds local copies, metadata and evidence. An explicit workspace selection takes precedence over UI convenience. Confirmed experience records are summaries, not conversation dumps.
- `.supermedicine` stores local state. Keep configuration, policies and audit records separate from immutable resources. [Path and backup guidance](../guides/WEB.md).
- `PermissionEngine.check()` enforces access. Conservative mode restricts operations; confirmed full access still runs as the current OS user.
- Model configuration separates provider name, API format, base URL, model and key source. A local index does not prevent a configured remote model from receiving excerpts.
- The terminal renderer uses Bun and an authenticated NDJSON bridge. Desktop uses the Web frontend and a managed local server. Neither requires an external assistant platform.
- Python caches imported plugin modules for the lifetime of the process. Restart the application after replacing plugin code, including files imported by the entry module.

[Runtime order](runtime-pipeline.md) · [Release layout](release-architecture.md) · [Security](../../SECURITY.md)
