# Retrieval provider contract

The Python service in `core/services/rag.py` selects the workspace index and constructs the evidence sent to the model. Provider adapters live in `plugins/rag/providers.py` and `plugins/rag/pubmed_provider.py`. The Rust edition stores its index separately in SQLite.

## Operations

| Operation | Provider responsibility |
| --- | --- |
| `connect()` | Return readiness metadata or a structured provider error. |
| `query(text, top_k=5)` | Rank matches and return a result envelope. Pass the query positionally because implementations use different parameter names. |
| `store_context(key, data)` | Store context in the selected provider scope. The base implementation uses memory. |
| `retrieve_context(key)` | Retrieve the value or return `None` for an absent key. |

Construct results with `make_rag_result`. The canonical fields are `status`, `provider`, `items`, `errors` and `metadata`. Each item should preserve its identifier, source or title, snippet, relevance score and available page information. The helper redacts sensitive fields and derives `results`, `relevance_scores` and `source_metadata` for older callers.

## Configuration and outcomes

The service defaults to local retrieval with `top_k=6`, `min_score=0.05` and a shared budget of 12,000 excerpt characters. It filters low scores, drops blank snippets and deduplicates by source, ID and content hash. A provider score ranks matches within a search.

| Situation | Service behavior |
| --- | --- |
| Local lookup | Read the selected `documents.json` and rank the current snapshot. A corrupt or unreadable index blocks generation with `rag_index_corrupt`. |
| Hybrid search | Start with local results. Under `external_fallback=local_only`, skip PubMed once either the item or text budget is full. |
| PubMed search | The service checks local evidence first and makes a permission-checked external request when allowed. A local-only request or a zero text budget prevents external retrieval. |
| External failure | The local fallback reports `degraded` with available sources. A required lookup under `external_fallback=error` blocks generation with `rag_external_unavailable`. |
| Paper reader | Verify the workspace instance, paper, page and selected text. The Python reader takes evidence from that page. A local match may locate a passage on a long page. |

Use a positive integer for `top_k`, a finite nonnegative `min_score`, a nonnegative character budget and a timeout of 1–120 seconds. Chunk overlap must be nonnegative and smaller than chunk size. Direct `rag.query` calls default to local search unless the caller requests another provider.

## Review a result

Distinguish a successful search with no matches (`empty`) from one that supplied evidence (`used`). Record the reason when a control or deterministic task skips automatic retrieval. Keep private endpoints, request bodies and credentials out of diagnostics.

[Workspace configuration](../../guides/getting-started.md) · [Execution order](../../architecture/runtime-pipeline.md)
