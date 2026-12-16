---
name: supermedicine-rag-query
description: RAG-based medical literature retrieval and context management for evidence-based research
---

# Retrieve evidence

Use `rag.query` to rank local records. Use `rag.context.store` and `rag.context.retrieve` with an explicit key and storage scope. The local provider uses BM25; a score is not a probability or a quality assessment.

```python
from tempfile import TemporaryDirectory
from plugins.rag.main import execute

with TemporaryDirectory() as folder:
    result = execute("rag.query", {
        "storage_dir": folder, "provider": "local", "query": "sample",
        "documents": [{"id": "s1", "text": "sample reading notes"}],
        "top_k": 1,
    })
    assert result["status"] == "success" and result["output"]["items"]
```

For a deterministic **mock** vector contract, not a live search:

```python
from plugins.rag.providers import RAGProviderConfig, MockExternalVectorStoreProvider

provider = MockExternalVectorStoreProvider(
    RAGProviderConfig(provider_type="external_vector", endpoint="mock://vector-store",
                      index_name="demo", api_key_env="SM_RAG_API_KEY"),
    records=[{"id": "s1", "text": "sample reading notes"}],
)
results = provider.query("sample", top_k=1)
assert results["items"]
```

Preserve source IDs and page numbers where available. Never report an empty result as supporting evidence. Use the permission-checked application path for any external lookup.

Human review is required. Use only configured OpenAI-compatible, Anthropic-compatible or OpenRouter metadata; show secrets as `<redacted>`. Without a runtime bridge, report degraded dispatch.
