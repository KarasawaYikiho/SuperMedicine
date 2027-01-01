# From task to result

First identify the runtime and operation. Looking up a status, opening an original or editing a record can complete locally. A question that needs a model follows the evidence and audit path below.

## Rust application

1. **Validate the request.** Resolve the workspace instance and check the question. Resolve the optional conversation cursor against the workspace instance, model revision and paper identity. Legacy reader clients may send up to three prior pairs with matching receipts. Prior turns help resolve references.
2. **Retrieve the evidence.** `App::ask` searches the selected workspace for up to six passages. `App::ask_paper` limits retrieval to one paper and uses the page, selected text and current question. Citations always refer to the current passages.
3. **Check permission.** `Research::ask_checked` validates evidence, the active model profile and the authorization for a remote request. A missing grant, a changed profile or insufficient evidence stops generation.
4. **Generate and review.** Single-agent mode is the default. In collaborative mode Delta coordinates the run, Alpha extracts exact quotations, Beta selects the evidence and Gamma writes. Dispatch rechecks the profile and source state. Recovery also validates the current evidence and grant.
5. **Record the outcome.** The service rejects a response if access changed while the request was in flight. It checks source numbers, finalizes the run and rechecks the library before saving an activity summary. Review the original passages to judge whether they support the claims.

## Python compatibility edition

`Kernel.execute_task` in `core/kernel/runtime.py` serializes tasks on the same Kernel, reloads configuration and selects the action and agent mode. Runtime health checks cover both required capabilities, RAG and Harness.

Harness begins one run and supplies its ID to the execution path. A failed start returns `harness_unavailable`. The Kernel applies the relevant workspace and permission checks and records the retrieval decision.

| Path | What to inspect |
| --- | --- |
| Workspace question | Local source matches, page references and the response to missing evidence |
| Reader question | Selected paper, current page or excerpt and accepted conversation context |
| Control command | `metadata.rag.skip_reason` is `control_task` |
| Deterministic plugin | `metadata.rag.skip_reason` is `deterministic_plugin` |
| Explicit collaboration | Role checks, shared run context and recovery checkpoints |

A failed external search can yield a marked local fallback. A damaged required index is an error. Keep both outcomes distinct from a successful search with no matches.

The Kernel finalizes every started run once, including denied, cancelled and failed tasks. A finalization failure returns `harness_unavailable`. Inspect the result status together with Harness, permission and retrieval metadata before presenting an answer.

## Conversation context

The transcript belongs to the window. A request supplies a server-issued cursor, never a browser-generated summary. The Rust and Python Web services keep at most 128 in-memory snapshots, each valid for up to two hours. Snapshots are bound to the workspace instance, model revision and optional paper. The OpenTUI parent retains trusted snapshots across short-lived workers. Clearing revokes the branch family. A late result cannot restore a cleared parent.

| Stage | Rule |
| --- | --- |
| Estimate | Count each run of up to four ASCII characters or one non-ASCII code point as one Token. Add eight per exchange and four for a summary. Exclude system instructions, the current question and retrieved passages. Provider-reported usage is displayed separately. |
| Plan | Default to 4,096 history Tokens. Accept 1,024–8,192. When a lowered budget overflows, form a temporary local view. With automation disabled, reject the next over-budget request and preserve the transcript. |
| Compact | After an accepted answer, trigger at 80% or on explicit request. Keep up to two recent complete exchanges within half the budget. Merge the rest with the previous summary, capped at one quarter of the budget and 1,024 Tokens. |
| Generate | Use the current authorized model for one summary call. A failed or empty summary falls back to a bounded local extract. Recheck identity and access on dispatch and before committing. |
| Continue | Commit a fresh cursor only after success. Regeneration uses the pre-question cursor. Switching branches restores the selected response’s cursor. The summary and recent turns help interpret references. Only fresh retrieval supplies citation evidence. |

The browser renders reviewed answers as text nodes and a limited Markdown subset. Inline PNG, JPEG, GIF and WebP data can render as images. HTML event handlers and external image URLs stay inert. Search, stars and exports stay local. The native progress endpoint reports phases without answer drafts. Rust clients may negotiate an NDJSON stream. Reading its body drives the request future, so disconnecting releases its progress registration. Only accepted answers produce text frames. The Python reader streams the same NDJSON events for conversational requests. It checks for cancellation before saving the next cursor. Python workspace chat uses WebSocket events for processing stages, redacted complete lines and the final result. The renderer collapses public steps when the answer finishes. Explicit analysis sections fold only when a nonempty conclusion is present. The timeline shows a checkpoint only when a successful response includes the updated snapshot.

The design follows [OpenCode’s compaction and recent-turn handling](https://github.com/anomalyco/opencode/blob/2d1bd21124dc87be6730a27bd1ee738f3920e86a/packages/core/src/session/compaction.ts) and [Codex’s separation of active compaction from completed events](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/tui/src/chatwidget/compaction.rs). The history budget is an application setting and is independent of each provider’s context limit.

## Model endpoints and output

A loopback BaseURL can use an optional key, a custom port and an explicit path prefix. A bare origin selects the root. Use `/v1` when the upstream expects it. The request builder adds the selected API suffix exactly once. A local proxy can forward data upstream, so the operator must verify the mapping.

Use PascalCase for English interface labels, preserving Chinese, brands, standard abbreviations, commands and original content. Redacted text log lines use `[LEVEL]EVENT_CODE: message`, such as `[INFO]LOG_MANUAL_ENTRY: saved`. Machine-readable objects retain their original field names. Older log entries remain readable.

## Appearance storage

Web preferences and a downscaled background are stored in IndexedDB for the current origin. Desktop WebViews use a private loopback port on each launch. Only the desktop server exposes `/api/v1/settings/appearance`. It checks the local origin and custom header and limits the payload. Rust uses an optional single-row SQLite table. Python atomically replaces `appearance.json` under the runtime data root. The image is re-encoded in the client and is independent of conversations and provider requests. Native and compatibility terminal themes use separate local preferences.

[System boundaries](ARCHITECTURE.md) · [Retrieval contract](../references/rag/provider-interface.md) · [Regression checks](../maintainers/quality-gates.md)
