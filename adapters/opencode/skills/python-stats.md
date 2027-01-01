---
name: supermedicine-python-stats
description: Statistical analysis tools in Python — descriptive statistics, t-test, ANOVA, linear regression
---

# Summarize numeric data

Identify the unit of observation and measurement scale. Count missing values and check for pairing or repeated measurements before comparing groups.

```python
from plugins.tools.python_stats.main import execute

first = [1.2, 2.3, 3.1, 4.0, 5.2]
second = [2.0, 2.5, 3.7, 4.8, 6.1]
summary = execute("stats.descriptive", {"data": first})
comparison = execute("stats.ttest", {"group1": first, "group2": second})
assert summary["status"] == comparison["status"] == "success"
```

- Use `stats.descriptive` to check counts, means, medians and standard deviations.
- Use `stats.ttest` for Welch's test on two independent groups with at least two observations each. State the group order when interpreting Cohen's d.
- Pass a list of groups to `stats.anova` for a one-way comparison. For `stats.regression`, keep the `x` and `y` values aligned by observation.

Report sample sizes, units, assumptions and exclusions. Check estimates and uncertainty against the input data. Identify any intervals the tool did not compute.

For model review, share authorized summaries through the configured OpenAI-compatible, Anthropic-compatible or OpenRouter connection. Mask keys as `<redacted>`. If the bridge is missing, report that dispatch is unavailable.
