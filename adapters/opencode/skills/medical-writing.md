---
name: supermedicine-medical-writing
description: Screen a manuscript against CONSORT, STROBE, PRISMA or STARD reporting items.
---

# Review reporting coverage

Identify the study design and select its local checklist. Ask for the design when the manuscript leaves it ambiguous.

| Study design | Checklist | Action |
| --- | --- | --- |
| Randomized trial | CONSORT 2010 | `standard.consort` |
| Observational study | STROBE 2007 | `standard.strobe` |
| Systematic review | PRISMA 2020 | `standard.prisma` |
| Diagnostic accuracy | STARD 2015 | `standard.stard` |

```python
from plugins.standards.medical_writing.main import execute

draft = "We randomized participants to two groups and recorded follow-up."
review = execute("standard.consort", {"text": draft})
assert review["status"] == "success"
items = review["output"]["details"]
```

Use keyword matches to locate candidate passages. Read each passage in context, check the relevant tables and supplements, and record the section or page. For each unresolved item, identify the missing information and ask the author for it. Keep suggested wording separate from reported findings.

For model review, send authorized text through the configured OpenAI-compatible, Anthropic-compatible or OpenRouter connection. Mask keys as `<redacted>`. If the bridge is missing, report that dispatch is unavailable.
