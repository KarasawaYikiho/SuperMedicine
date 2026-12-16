# From task to result

`core/kernel/runtime.py` owns an execution. A status query or workspace file operation is not itself a model request.

1. **Validate.** Required Harness and RAG plugins must be usable, not merely listed in a manifest. Surface their health through `RuntimeCapabilities`. Stop on required capability failure.
2. **Begin once.** Harness assigns a run ID. A failed start is reported as unavailable; it is not a successful run with empty metadata.
3. **Route.** Classify the task, resolve the workspace and apply the relevant permission checks before protected actions.
4. **Execute.** Reuse the evidence and run context for the selected path. Record denial, cancellation and errors as outcomes.
5. **Finalize once.** Close a started run even on failure. Report a finalization failure, not a normal success. Return the result and available lifecycle, permission and retrieval metadata.

| Path | Evidence behavior |
| --- | --- |
| Knowledge generation | Search locally first. In a scoped library with no matching evidence, report insufficiency. |
| Deterministic plugin or control | Record why retrieval was skipped. Missing sources and skipped retrieval are different states. |
| Explicit collaboration | Delta coordinates Alpha analysis, Beta review and Gamma writing within the same lifecycle. Checkpoints support recovery; roles do not imply independent models. |

Single-agent execution is the default. An external search failure may allow a marked local fallback; corrupt required local storage must not be treated as an empty library.

[Retrieval contract](../references/rag/provider-interface.md) · [Regression checks](../maintainers/quality-gates.md)
