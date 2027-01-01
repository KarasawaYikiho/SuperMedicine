# From task to result

First identify the runtime and operation. Looking up a status, opening an original or editing a record can complete locally. A question that needs a model follows the evidence and audit path below.

## Rust application

1. **Validate the request.** Resolve the workspace instance and check the question. The reader accepts up to three prior question and answer pairs. Each pair must match a recent receipt for that workspace instance and paper. Prior turns help resolve references.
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

[System boundaries](ARCHITECTURE.md) · [Retrieval contract](../references/rag/provider-interface.md) · [Regression checks](../maintainers/quality-gates.md)
