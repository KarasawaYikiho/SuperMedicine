---
name: supermedicine
description: Check the local Claude Code CLI and run authorized SuperMedicine requests.
---

# SuperMedicine · optional Claude Code adapter

Users interact with **SuperMedicine**. Internal roles supply workflow context. If the Claude Code CLI is missing, the rest of SuperMedicine remains available.

## Installation Manifest Entry

`install.json` registers `claude-code` with entry file: `adapters/claude_code/SKILL.md` and module `adapters/claude_code/adapter.py`.

The adapter supports three tools.

| Tool | Result |
| --- | --- |
| `claude.capabilities` | Declared capabilities and limits |
| `claude.runtime_status` | Availability of the local CLI |
| `claude.invoke` | `claude --print` only after runtime authorization |

Report denials, timeouts, invalid input, unsupported operations and unavailable runtimes separately. Native Claude Code skill loading and subagent dispatch are unavailable.

## Provider and data policy

Use SuperMedicine settings, `SM_LLM_*` or environment references such as `OPENAI_API_KEY` and `ANTHROPIC_API_KEY`. Confirm authorization before sending data to OpenAI-compatible and Anthropic-compatible endpoints or OpenRouter. Replace secrets with `<redacted>` and omit private endpoints and raw logs.

## Core examples

These Python examples call local plugins directly. The first creates a temporary search index.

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

The formatter accepts bibliographic metadata. This example uses a fictional article.

```python
from plugins.standards.medical_citation.ama_format import AMAFormatter, JournalArticle

formatter = AMAFormatter()
citation = formatter.format_journal(JournalArticle(
    authors=["Alex Example"], title="Example only", journal="Demo",
    year=2024, volume="331", pages="1-2",
))
assert "Example only" in citation
```

Use the shared runtime for real requests. Cite the source and page for each claim. If the search finds no evidence, report that gap separately from any negative findings in the papers.
