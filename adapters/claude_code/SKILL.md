---
name: supermedicine
description: SuperMedicine is the single user-facing Claude Code optional-adapter surface for the modular medical research assistant framework with RAG, Harness, statistical analysis tools, medical writing standards (CONSORT/STROBE/PRISMA/STARD), citation formatting (AMA/Vancouver), internal role-context orchestration, and runtime permission enforcement.
---

# SuperMedicine · optional Claude Code adapter

Use this adapter to check the local CLI or request an authorized invocation. The only user-facing Agent/surface is **SuperMedicine**. Each internal role is workflow context, not a Claude Code Agent. A missing CLI is an optional integration failure, not a SuperMedicine core failure.

## Installation Manifest Entry

`install.json` registers `claude-code` with entry file: `adapters/claude_code/SKILL.md` and module `adapters/claude_code/adapter.py`.

Supported adapter tool IDs are limited to:

| Tool | Result |
| --- | --- |
| `claude.capabilities` | Declared capabilities and limits |
| `claude.runtime_status` | Availability of the local CLI |
| `claude.invoke` | `claude --print` only after runtime authorization |

Return denial, timeout, invalid input, unsupported operation or unavailable runtime explicitly. No native Claude Code skill loading is implemented. No native Claude Code subagent dispatch is implemented.

## Provider and data policy

Use SuperMedicine settings, `SM_LLM_*` or provider environment references such as `OPENAI_API_KEY` and `ANTHROPIC_API_KEY`. OpenAI-compatible and Anthropic-compatible endpoints and OpenRouter are provider configurations, not permission to send data. Use `<redacted>`, never plaintext API key examples, private endpoints or raw logs.

## Core examples

These local Python examples illustrate plugin behavior, not additional adapter tools. For a disposable search:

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

For formatting, supply known metadata. This example is fictional:

```python
from plugins.standards.medical_citation.ama_format import AMAFormatter, JournalArticle

formatter = AMAFormatter()
citation = formatter.format_journal(JournalArticle(
    authors=["Alex Example"], title="Example only", journal="Demo",
    year=2024, volume="331", pages="1-2",
))
assert "Example only" in citation
```

Use the shared runtime for real requests. Keep citations tied to sources and distinguish missing evidence from a negative finding. SuperMedicine does not provide clinical advice. Research outputs require human expert review.
