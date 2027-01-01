---
name: supermedicine-r-survival
description: Survival analysis tools via R — Kaplan-Meier estimation, log-rank test, Cox proportional hazards
---

# Inspect time-to-event data

Define the time origin, units and event. Keep each follow-up time paired with its indicator. Code an observed event as `1` and censoring as `0`.

```python
from plugins.tools.r_survival.main import execute

follow_up = {"times": [5, 10, 15, 20, 25], "events": [1, 1, 0, 1, 0]}
curve = execute("r.survival.km", follow_up)
assert curve["status"] == "success" and curve["output"]["time_points"]
```

Check censoring and risk sets at event times against the follow-up records. For `r.survival.logrank`, provide `times1` and `events1` for one group and `times2` and `events2` for the other. For `r.survival.cox`, align every column in `covariates` with the follow-up rows and review the proportional hazards assumption.

The default backend is Python. To request R, include `"backend": "r"` and verify that R 4.3+, `survival` and rpy2 (the `r` extra) are installed. Report `plugin_unavailable` if that backend is missing. Name the backend that produced the result.

For model review, share authorized summaries through the configured OpenAI-compatible, Anthropic-compatible or OpenRouter connection. Mask keys as `<redacted>`. If the bridge is missing, report that dispatch is unavailable.
