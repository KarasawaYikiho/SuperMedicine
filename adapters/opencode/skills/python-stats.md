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

Report sample sizes, the method and its assumptions. Verify estimates and uncertainty against the input data.

Use configured OpenAI-compatible, Anthropic-compatible or OpenRouter settings. Mask secrets as `<redacted>`. If the runtime bridge is missing, report that dispatch is unavailable.
