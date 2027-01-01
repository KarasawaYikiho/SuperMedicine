---
name: supermedicine-r-survival
description: Survival analysis tools via R — Kaplan-Meier estimation, log-rank test, Cox proportional hazards
---

# Inspect time-to-event data

Verify time units and event coding. Keep times and event indicators paired. Select `r.survival.km` for a curve, `r.survival.logrank` for a group comparison or `r.survival.cox` for proportional hazards.

```python
from plugins.tools.r_survival.main import execute

result = execute("r.survival.km", {
    "times": [5, 10, 15, 20, 25],
    "events": [1, 1, 0, 1, 0],
})
assert result["status"] == "success" and result["output"]["time_points"]
```

Distinguish the Python implementation from the optional R backend. Request `"backend": "r"` only with R 4.3+, `survival` and rpy2 (the `r` extra). Report `plugin_unavailable` when dependencies are absent; do not relabel a Python result as an R fit.

Check censoring and risk sets against the original follow-up records.

Use configured OpenAI-compatible, Anthropic-compatible or OpenRouter settings. Mask secrets as `<redacted>`. If the runtime bridge is missing, report that dispatch is unavailable.
