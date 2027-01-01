---
name: supermedicine-harness-monitor
description: Agent monitoring, quality assessment, and execution sandbox for medical research workflows
---

# Inspect a Harness run

Identify the task ID and the authorized checkpoint directory. Check whether Harness can respond before inspecting the run.

```python
from plugins.harness.main import execute

health = execute("harness.runtime.health", {})
assert health["status"] == "success"
assert health["output"]["required"] and health["output"]["healthy"]
```

Use `harness.integration.checkpoint` with `checkpoint_dir` and `task_id` to review one task. For a directory summary, pass `checkpoint_dir` to `harness.integration.checkpoint_all`. Report missing or invalid checkpoints separately from task failures. Read the final outcome even when all expected checkpoints exist.

| Investigation | Actions | Input |
| --- | --- | --- |
| Access decisions | `harness.monitor.permission_audit`, `harness.monitor.denied_actions`, `harness.monitor.anomaly` | `audit_log_path` |
| Latency and failures | `harness.monitor.performance`, `harness.monitor.failure_patterns` | `performance_log_path` |

Summarize counts and patterns over the reviewed interval. Keep raw logs local. For model review, send authorized aggregates through the configured OpenAI-compatible, Anthropic-compatible or OpenRouter connection. Replace credentials with `<redacted>`. If the bridge is missing, report that dispatch is unavailable.
