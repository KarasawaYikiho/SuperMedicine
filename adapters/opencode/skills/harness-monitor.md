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

The health action describes the plugin, not a particular run. For an authorized review use `harness.monitor.permission_audit`, `harness.monitor.denied_actions`, `harness.monitor.performance`, `harness.monitor.anomaly` or `harness.monitor.failure_patterns`. Return counts and relevant patterns, not raw logs. Monitoring cannot certify research quality.

Human review is required. Use only configured OpenAI-compatible, Anthropic-compatible or OpenRouter metadata; show secrets as `<redacted>`. Without a runtime bridge, report degraded dispatch.
