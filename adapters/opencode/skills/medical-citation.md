---
name: supermedicine-medical-citation
description: Medical citation formatting — AMA and Vancouver styles
---

# Format a known source

Look up `source_id` in the supplied `sources`. Resolve conflicting titles, dates or identifiers before formatting. Ask for the missing record if the lookup fails.

Use `standard.citation.ama` or `standard.citation.vancouver` to preserve the connection to the source. This example uses a fictional journal article.

```python
from plugins.standards.medical_citation.main import execute

article = {
    "reference_type": "journal", "authors": ["Alex Example"],
    "title": "A sample report", "journal": "Example Journal",
    "year": 2024, "volume": "331", "pages": "1-2",
}
result = execute("standard.citation.ama", {
    "source_id": "ref-1", "sources": {"ref-1": article},
})
assert result["status"] == "success"
citation = result["output"]["citation"]
```

For a verified record already in memory, the AMA formatter also accepts a typed article.

```python
from plugins.standards.medical_citation.ama_format import AMAFormatter, JournalArticle

formatter = AMAFormatter()
citation = formatter.format_journal(JournalArticle(
    authors=["Alex Example"], title="A sample report", journal="Example Journal",
    year=2024, volume="331", pages="1-2",
))
assert "A sample report" in citation
```

Compare the formatted fields with the original publication. Read the cited passage and check that it supports the specific claim.

For model review, share authorized fields through the configured OpenAI-compatible, Anthropic-compatible or OpenRouter connection. Mask keys as `<redacted>`. If the bridge is missing, report that dispatch is unavailable.
