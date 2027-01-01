---
name: supermedicine
description: Check the local Claude Code CLI and run authorized SuperMedicine requests.
---

# SuperMedicine · optional Claude Code adapter

Users interact with **SuperMedicine**. Internal roles supply workflow context. Use this adapter when a user requests the local Claude Code CLI and has authorized the request.

## Installation Manifest Entry

`install.json` registers `claude-code` with entry file: `adapters/claude_code/SKILL.md`. The Python implementation lives in `adapters/claude_code/adapter.py`.

| Tool | When to call it | What to inspect |
| --- | --- | --- |
| `claude.capabilities` | Before choosing a tool | Supported actions, limits and runtime status |
| `claude.runtime_status` | Before sending a prompt | Whether the configured command is on PATH |
| `claude.invoke` | After permission checks | A nonempty `prompt` or `task`, the timeout and the returned status |

Set `dry_run` to `true` to preview the command. A live invocation passes the prompt to `claude --print` in the project directory. If the command is missing, report `runtime_unavailable`. The rest of SuperMedicine remains available. Respect a denial and distinguish invalid input, timeout and command failure in the response.

Native Claude Code skill loading and subagent dispatch are unavailable.

## Provider and data policy

Confirm authorization before sending data. Check which account and destination the local CLI uses. Its runtime configuration can differ from the model configured in SuperMedicine.

SuperMedicine supports OpenAI-compatible and Anthropic-compatible endpoints and OpenRouter. Use settings or environment references such as `SM_LLM_API_KEY`, `OPENAI_API_KEY` and `ANTHROPIC_API_KEY`. Replace secret values with `<redacted>`. Keep private URLs, raw logs and identifiable records out of prompts.

## Core examples

These local Python examples use fictional records. In the application, route requests through the Kernel so permissions and audit checks apply.

Search the text in an isolated index. Keep the source and page for each claim. An empty search can indicate missing text or a poor query. Describe it separately from negative findings reported by an author.

```python
from tempfile import TemporaryDirectory
from plugins.rag.main import execute

with TemporaryDirectory() as folder:
    result = execute("rag.query", {
        "storage_dir": folder,
        "provider": "local",
        "query": "follow-up",
        "documents": [{"id": "paper-1", "text": "Follow-up lasted six months."}],
        "top_k": 1,
    })
    assert result["status"] == "success"
    assert result["output"]["items"]
```

Format a verified record after checking the supporting passage.

```python
from plugins.standards.medical_citation.ama_format import AMAFormatter, JournalArticle

record = JournalArticle(
    authors=["Jo Example"], title="Follow-up reporting", journal="Demo Journal",
    year=2024, volume="12", pages="4-7",
)
reference = AMAFormatter().format_journal(record)
assert record.title in reference
```
