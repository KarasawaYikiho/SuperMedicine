---
name: supermedicine-harness-monitor
description: Agent monitoring, quality assessment, and execution sandbox for medical research workflows
---

# Inspect a Harness run

Start with the run or task ID. Use `harness.integration.checkpoint` for one task or `harness.integration.checkpoint_all` for a checkpoint directory. Report missing or invalid checkpoints separately from failed tasks.

```python
from plugins.harness.main import execute

result = execute("harness.runtime.health", {})
assert result["status"] == "success" and result["output"]["required"]
```

The health action checks the plugin. To review a run, use the authorized actions `harness.monitor.permission_audit`, `harness.monitor.denied_actions`, `harness.monitor.performance`, `harness.monitor.anomaly` or `harness.monitor.failure_patterns`. Summarize counts and patterns. Keep raw logs private.

Use configured OpenAI-compatible, Anthropic-compatible or OpenRouter settings. Mask secrets as `<redacted>`. If the runtime bridge is missing, report that dispatch is unavailable.
