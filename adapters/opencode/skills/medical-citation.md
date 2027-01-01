---
name: supermedicine-medical-citation
description: Medical citation formatting — AMA and Vancouver styles
---

# Format a known source

Resolve `source_id` against the supplied `sources` first. Use `standard.citation.ama` or `standard.citation.vancouver` for the requested style. If the source is missing, ambiguous or invalid, ask for metadata instead of creating a citation.

This fictional article illustrates the direct formatter:

```python
from plugins.standards.medical_citation.ama_format import AMAFormatter, JournalArticle

formatter = AMAFormatter()
citation = formatter.format_journal(JournalArticle(
    authors=["Alex Example"], title="Example only", journal="Demo",
    year=2024, volume="331", pages="1-2",
))
assert "Example only" in citation
```

The plugin API also retains the source lookup:

```python
from plugins.standards.medical_citation.main import execute

result = execute("standard.citation.ama", {
    "source_id": "demo",
    "sources": {"demo": {
        "reference_type": "journal", "authors": ["Alex Example"],
        "title": "Example only", "journal": "Demo", "year": 2024,
        "volume": "331", "pages": "1-2",
    }},
})
assert result["status"] == "success" and result["output"]["citation"]
```

Compare the reference with the original record. Check the cited passage for support before attaching it to a claim.

Use configured OpenAI-compatible, Anthropic-compatible or OpenRouter settings. Mask secrets as `<redacted>`. If the runtime bridge is missing, report that dispatch is unavailable.
