---
name: supermedicine-python-stats
description: Statistical analysis tools in Python — descriptive statistics, t-test, ANOVA, linear regression
---

# Summarize numeric data

Check the unit of observation, missingness, grouping and pairing before choosing an action. Use `stats.descriptive` for an initial summary. Request comparisons, ANOVA or regression only when the data and assumptions support them.

```python
from plugins.tools.python_stats.main import execute

summary = execute("stats.descriptive", {"data": [1.2, 2.3, 3.1, 4.0, 5.2]})
comparison = execute("stats.ttest", {
    "group1": [1, 2, 3, 4, 5], "group2": [2, 3, 4, 5, 6],
})
assert summary["status"] == comparison["status"] == "success"
```

Report the actual input counts, method and limitations. Do not turn a prototype calculation into a clinical conclusion. Verify estimates and uncertainty independently.

Human review is required. Use only configured OpenAI-compatible, Anthropic-compatible or OpenRouter metadata; show secrets as `<redacted>`. Without a runtime bridge, report degraded dispatch.
