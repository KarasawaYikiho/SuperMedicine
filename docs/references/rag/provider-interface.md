# Retrieval provider contract

`core/services/rag.py` chooses the task scope. `plugins/rag/providers.py` supplies local storage and ranking; `plugins/rag/pubmed_provider.py` handles the optional external source.

## Operations

| Operation | Expected behavior |
| --- | --- |
| `connect()` | Report provider readiness or a structured failure |
| `query(query_text, top_k=5)` | Return ranked items with provenance; do not infer source quality from score |
| `store_context(key, data)` | Store context in the selected scope |
| `retrieve_context(key)` | Return the stored value or indicate absence |

Pass an explicit storage directory. Keep `documents.json` authoritative. Derived in-memory search state must reflect the exact file contents; an unreadable or invalid index is not an empty result.

## Configuration and outcomes

- `local` searches locally. `hybrid` and `pubmed` can add permission-checked external results. A local-only request must not perform that lookup.
- `top_k` is positive; `min_score` is finite and nonnegative. `max_context_chars` limits excerpt text. Chunk overlap must be smaller than chunk size. [Example configuration](../../guides/getting-started.md).
- External requests use `timeout_seconds` (1–120). `external_fallback: local_only` permits a marked local fallback; `error` propagates failure.
- Preserve source identifiers, page information when present, provider and diagnostics. Distinguish empty evidence, skipped retrieval and a failed provider. Do not expose keys, private endpoints or raw request bodies.

For deterministic plugins and control tasks, record the skip reason. For knowledge tasks, inspect retrieved evidence before using the answer. [Execution order](../../architecture/runtime-pipeline.md)
