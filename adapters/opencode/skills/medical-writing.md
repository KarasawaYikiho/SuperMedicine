---
name: supermedicine-medical-writing
description: Screen a manuscript against CONSORT, STROBE, PRISMA or STARD reporting items.
---

# Review reporting coverage

Choose the project's reference by design. Ask if the design is unclear.

| Report | Local reference | Action |
| --- | --- | --- |
| Randomized trial | CONSORT 2010 | `standard.consort` |
| Observational study | STROBE 2007 | `standard.strobe` |
| Systematic review | PRISMA 2020 | `standard.prisma` |
| Diagnostic accuracy | STARD 2015 | `standard.stard` |

```python
from plugins.standards.medical_writing.main import execute

result = execute("standard.consort", {"text": "Example randomized trial abstract."})
assert result["status"] == "success"
details = result["output"]["details"]
```

The checklist uses keyword matches. Check each flagged item in the manuscript, record its location and ask about missing methods or results.

Use configured OpenAI-compatible, Anthropic-compatible or OpenRouter settings. Mask secrets as `<redacted>`. If the runtime bridge is missing, report that dispatch is unavailable.
