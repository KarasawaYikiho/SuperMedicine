---
name: supermedicine-medical-writing
description: Medical writing standards compliance checking — CONSORT, STROBE, PRISMA, STARD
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

Check each flagged item in the manuscript and return its location or a request for clarification. A keyword match is not proof of compliance or clinical validity. Do not fill gaps with invented methods or results.

Human review is required. Use only configured OpenAI-compatible, Anthropic-compatible or OpenRouter metadata; show secrets as `<redacted>`. Without a runtime bridge, report degraded dispatch.
