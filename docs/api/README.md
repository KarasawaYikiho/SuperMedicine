# API map

Start the local server with `supermedicine web`. The default base URL is `http://127.0.0.1:8000`. Keep it on loopback unless you have configured authentication and transport protection.

## Web requests

| Method and path | Purpose |
| --- | --- |
| `GET /api/v1/health` | Process readiness only; expect `{"status":"ok"}` |
| `GET /api/v1/status` | Project and runtime capabilities, including required components |
| `POST /api/v1/chat` | Submit a message to the shared runtime |
| `GET /api/v1/tools/scan` | Inspect the tool catalog |
| `POST /api/v1/workspaces/{workspace_id}/tools/{language}/{tool_id}/prepare` | Validate a workspace tool request, not its scientific result |

For an imported `python-data-analysis` tool, a preview request can use:

```json
{
  "dry_run": true,
  "parameters": {"tool_kind": "correlation", "columns": "x1,x2"}
}
```

See `core/web/routes.py` for the other workspace, paper, experience, logging, configuration and permission routes. Do not put credentials in URLs or shared request captures.

## Python ownership

| Need | Start with |
| --- | --- |
| Task routing and health | `core.kernel.Kernel`, `core.plugin_registry.PluginRegistry` |
| Configuration and models | `core.config_center.ConfigCenter`, `core.llm_manager.LLMConfigManager` |
| Scoped storage and tools | `core.workspace.WorkspaceManager`, `core.workspace_tools.WorkspaceToolService` |
| Events and sessions | `core.event_bus.EventBus`, `core.session_manager.SessionManager` |
| Policy decisions and audit | `permission.engine.PermissionEngine`, `permission.audit.AuditLogger` |

Prefer the CLI or service interfaces for automation. Internal module locations can change. [Examples](../examples/README.md) · [Retrieval providers](../references/rag/provider-interface.md)
