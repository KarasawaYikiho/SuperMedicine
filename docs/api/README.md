# Local HTTP API

[Start the app](../guides/INSTALL.md) · [Create a sample library](../guides/getting-started.md) · [CLI equivalents](../examples/README.md)

Start one server. Both default to `http://127.0.0.1:8000`. The editions use separate data stores.

| Edition | Command | Request requirements |
| --- | --- | --- |
| Rust on Windows | `.\SuperMedicineNative.exe web` | Send `X-SuperMedicine: 1` on every `/api/` request, including reads. Use the exact host and port printed at startup. Browser requests must come from the same origin. |
| Python | `supermedicine web` | When token authentication is enabled, send `Authorization: Bearer TOKEN`. A non-loopback listener requires `--auth-token-file`. Use HTTPS and restrict access to trusted clients. |

Keep tokens out of URLs, logs and shared request captures.

## Read a native workspace

This PowerShell example reads the service status and lists papers in the `demo` workspace. If the workspace is missing, create it first or change the ID in the filter.

```powershell
$api = 'http://127.0.0.1:8000/api/v1'
$headers = @{ 'X-SuperMedicine' = '1' }
Invoke-RestMethod -Uri "$api/health" -Headers $headers
$workspaces = Invoke-RestMethod -Uri "$api/workspaces" -Headers $headers
$workspace = $workspaces | Where-Object { $_.id -ceq 'demo' }
if (-not $workspace.instance_id) { throw 'Select an existing workspace' }
$headers['X-Workspace-Instance'] = $workspace.instance_id
$id = [uri]::EscapeDataString($workspace.id)
Invoke-RestMethod -Uri "$api/workspaces/$id/papers" -Headers $headers
```

The native server checks both the workspace ID and `X-Workspace-Instance` on scoped requests, including chat. Recreating a workspace with the same ID changes its instance. On `workspace_changed`, reload the list and confirm the intended workspace before retrying. The Python reader also accepts the instance header for paper details, page reads and questions.

## Find a route

Use `/api/v1` as the prefix. In the table, `{ws}` identifies a workspace and `{paper}` identifies one of its papers. Encode each path segment separately. Send JSON with `Content-Type: application/json` unless the route takes file bytes.

| Method and path | Result or input |
| --- | --- |
| `GET /health` | A ready server returns `{"status":"ok"}`. |
| `GET /status` | Runtime capabilities and configuration status. Rust includes the current `model.revision`. |
| `GET /workspaces` | Available workspaces. Use the returned IDs in subsequent requests. |
| `GET /workspaces/{ws}/papers` | Papers in the selected workspace. |
| `GET /workspaces/{ws}/papers/{paper}/pages/1` | Extracted text for the first page. Page numbers start at 1. |
| `POST /workspaces/{ws}/papers/{paper}/find` | Send `{"query":"results"}` and `X-Workspace-Instance`. Literal, case-insensitive search within one paper, up to 160 characters. Each hit is `[page, start, end]` with a 1-based page and zero-based, half-open UTF-16 offsets into the page text. `truncated` indicates more than 10,000 hits. |
| `POST /workspaces/{ws}/papers/{paper}/ask` | A question scoped to one paper. See the reader example below. |
| `POST /chat` | Workspace question with `workspace_id` and `message`. Rust also requires the current model revision. |
| `GET /llm/current` | Python model destination, revision and remote flag. Rust exposes these fields under `GET /status`. |
| `POST /chat/context` | Compact or clear a conversation. |
| `GET /chat/progress/{request_id}` | Rust processing phase for one request. |
| `GET /tools/scan` | Available tools for the running edition. |
| `POST /workspaces/{ws}/tools/{language}/{tool_id}/prepare` | Check the parameters for an enabled tool and return a preview. |

### Import and search

- **Rust** — Send file bytes up to 64 MiB to `POST /workspaces/{ws}/papers/upload?filename=sample.txt`. Encode the filename in the query string. Check `index_status` and `warnings`. Search the local index with `GET /workspaces/{ws}/search?q=revised`.
- **Python** — Send `{"source_path":"C:/Reading/sample.txt"}` to `POST /workspaces/{ws}/papers`. The file must be accessible to the service on its host computer.

### Ask about one page

After importing the [sample text](../guides/getting-started.md), choose the paper ID and read page 1. A Python reader request can use the following body.

```json
{
  "page": 1,
  "message": "When was the report revised?",
  "selection": "The report was revised in July.",
  "history": []
}
```

For **Rust**, add `expected_revision` with the value of `model.revision` from `GET /status`. For a remote model, review the destination and data first, then set `allow_remote` to `true` for that request. Apply the same rules to `POST /chat`. On `model_changed`, reload the status and review the new destination.

Keep `message` within 2,000 characters. The optional `selection` must match text on the requested page and fit within 4,000 characters. For earlier clients without `conversation`, optional `history` accepts up to three complete exchanges as alternating `{"role":"user","content":"…"}` and `{"role":"assistant","content":"…"}` objects. Check returned citations against the page text.

### Continue a conversation

For `POST /chat` or a paper question, send `conversation` in place of `history`. Use the revision returned by the runtime, and approve any remote destination before setting `allow_remote`. With `auto` enabled, the grant also covers one additional summary request when needed.

```json
{
  "workspace_id": "demo",
  "message": "What date did the report give?",
  "expected_revision": "<current revision>",
  "allow_remote": false,
  "conversation": {"budget": 4096, "auto": true}
}
```

After success, copy only `context.cursor` into the next `conversation` object. Keep the same workspace instance, paper and model. The returned `context` also contains `used`, `budget`, `turns`, `retained`, `compacted`, `method` (`none`, `model` or `local`) and `summary`. Never supply a client-generated summary. Python WebSocket clients can pass `workspace_instance` with the same fields.

For `POST /chat/context`, replace `message` with `action` set to `compact` or `clear`. Supply the cursor and add `paper_id` for a paper conversation. Clearing requires no model call. Handle `context_full` by increasing the budget or requesting compaction, `context_empty` by waiting for a completed turn and `context_expired` by starting without a cursor.

Rust accepts an optional UUID `request_id`. While the request runs, poll `GET /chat/progress/{request_id}?workspace_id=demo` with the same instance header and optional `paper_id`. The `phase` field can be `retrieving`, `generating`, `reviewing`, `compacting` or `idle`. Only the original POST returns the answer.

### Stream a reply

For Rust workspace or paper questions, set `Accept: application/x-ndjson` and include a fresh lowercase UUIDv4 in `request_id`. For Python `POST /workspaces/{ws}/papers/{paper_id}/ask`, send the same header and a `conversation` object. Python does not require `request_id`.

Read UTF-8 lines. Each line is a JSON object. Handle ordinary HTTP errors before reading events.

| Event `type` | Payload |
| --- | --- |
| `phase` | `phase` names the current step. |
| `delta` | Append `text` in arrival order. The server sends these chunks after review. |
| `done` | `result` carries status, context, citations and other metadata. Combine it with the appended text. |
| `error` | `error.code` identifies the failure. Discard partial output. |

A disconnected stream with no terminal event is incomplete. Requests without the required streaming fields return a single JSON response. Python `/ws/chat` sends `progress` events for public stages and redacted lines, then `result` or `error`.

### Preview a calculation

In Rust, enable the tool with `POST /workspaces/{ws}/tools` and `{"selections":["rust/stats.descriptive"]}`. Send this body to `POST /workspaces/{ws}/tools/rust/stats.descriptive/prepare`.

```json
{
  "dry_run": true,
  "parameters": {"data": [2, 4, 6]}
}
```

The preview returns `executed: false`. To calculate, send `{"data":[2,4,6]}` directly to `POST /workspaces/{ws}/tools/rust/stats.descriptive/run`. Expect `output.mean` to equal 4.

The Python compatibility service prepares commands for imported Python or R tools. For `python/python-data-analysis` use `{"dry_run":true,"parameters":{"tool_kind":"correlation","columns":"x1,x2"}}` with the prepare route. Review the command, input paths and dependencies before running any script separately.

[Native routes](../../src/web.rs) · [Native library](../../src/web/library.rs) · [Native tools](../../src/web/tools.rs) · [Python routes](../../core/web/routes.py) · [Retrieval providers](../references/rag/provider-interface.md)
