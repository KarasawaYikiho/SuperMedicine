---
name: supermedicine-rag-query
description: RAG-based medical literature retrieval and context management for evidence-based research
---

# Retrieve evidence

Choose the workspace and search terms. The local provider ranks passages with BM25. Use the ranking to decide what to read first. Evaluate study quality from the original paper.

```python
from tempfile import TemporaryDirectory
from plugins.rag.main import execute

with TemporaryDirectory() as folder:
    result = execute("rag.query", {
        "storage_dir": folder, "provider": "local", "query": "follow-up",
        "documents": [{"id": "s1", "text": "Follow-up lasted one year."}],
        "top_k": 1,
    })
    assert result["status"] == "success" and result["output"]["items"]
```

Keep source IDs and page numbers with each excerpt. Report an empty search separately from an unavailable index. To reuse context, pass the same explicit key and storage scope to `rag.context.store` and `rag.context.retrieve`.

Use the application permission check for external searches. To exercise the vector provider interface offline, use the mock with a fixed record.

```python
from plugins.rag.providers import MockExternalVectorStoreProvider, RAGProviderConfig

config = RAGProviderConfig(
    provider_type="external_vector", endpoint="mock://vector-store",
    index_name="demo", api_key_env="SM_RAG_API_KEY",
)
provider = MockExternalVectorStoreProvider(
    config, records=[{"id": "s1", "text": "Follow-up lasted one year."}],
)
assert provider.query("lasted", top_k=1)["items"][0]["score"] > 0
```

For model review, send authorized passages through the configured OpenAI-compatible, Anthropic-compatible or OpenRouter connection. Mask keys as `<redacted>`. If the bridge is missing, report that dispatch is unavailable.
