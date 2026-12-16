# System boundaries

SuperMedicine has one research runtime. A surface translates user input into a service request; the service owns the operation. Switching from desktop to CLI must not silently change the workspace, policy or evidence scope.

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

[Runtime order](runtime-pipeline.md) · [Release layout](release-architecture.md) · [Security](../../SECURITY.md)
