from __future__ import annotations

from agents.checkpoint import CheckpointManager
from core.runtime_pipeline import HarnessRuntime
from plugins.harness.monitor import AgentPerformanceMonitor


def test_harness_runtime_finalizes_a_run_once_and_records_performance(tmp_path):
    checkpoints = CheckpointManager(tmp_path / "checkpoints")
    monitor = AgentPerformanceMonitor(tmp_path / "performance.jsonl")
    runtime = HarnessRuntime(checkpoints, monitor)

    run = runtime.begin(task="summarize evidence", entrypoint="cli", agent_mode="single")
    runtime.stage(run, "rag", rag_status="empty")
    final = runtime.finalize(run, status="success", output={"answer": "ok"})
    repeated = runtime.finalize(run, status="failed")

    assert run.run_id != ""
    assert final["finalized"] is True
    assert repeated == final
    assert checkpoints.load_latest(run.run_id)["state"] == "completed"
    assert monitor.get_stats("alpha")["alpha"]["total"] == 1


def test_checkpoint_publish_failure_preserves_previous_step(tmp_path, monkeypatch):
    from pathlib import Path

    import pytest

    checkpoints = CheckpointManager(tmp_path / "checkpoints")
    step_dir = checkpoints.save("run", 1, "running")

    def fail_replace(self, target):
        raise OSError("simulated disk write failure")

    monkeypatch.setattr(Path, "replace", fail_replace)
    with pytest.raises(OSError, match="simulated disk write failure"):
        checkpoints.save("run", 1, "completed")
    assert checkpoints.load("run", 1)["state"] == "running"
    assert [path.name for path in step_dir.iterdir()] == ["status.json"]


def test_monitor_does_not_merge_streaks_across_agents(tmp_path):
    monitor = AgentPerformanceMonitor(tmp_path / "performance.jsonl")
    monitor.record("alpha", "a1", 1, success=False)
    monitor.record("beta", "b1", 1, success=False)
    monitor.record("alpha", "a2", 1, success=False)
    assert monitor.detect_failure_patterns() == []
    monitor.record("beta", "b2", 1, success=True)
    monitor.record("alpha", "a3", 1, success=False)
    assert monitor.detect_failure_patterns() == [
        {"agent_id": "alpha", "consecutive_failures": 3}
    ]
