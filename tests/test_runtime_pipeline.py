from __future__ import annotations

import pytest

from agents.checkpoint import CheckpointManager
from core.runtime_pipeline import HarnessRuntime
from plugins.harness.monitor import AgentPerformanceMonitor, CheckpointVerifier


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


def test_checkpoint_rejects_ambiguous_names_and_linked_status(tmp_path):
    checkpoints = CheckpointManager(tmp_path / "checkpoints")
    for name in ("..", "a/b", "a\\b", "C:other", "", "bad\0id", "NUL", "other."):
        with pytest.raises(ValueError):
            checkpoints.save(name, 1, "running")
        with pytest.raises(ValueError):
            checkpoints.load_latest(name)
    for step in (False, -1, 1.2, "0/other"):
        with pytest.raises(ValueError):
            checkpoints.save("run", step, "running")
    checkpoints.save("run", 1, "running")
    broken = tmp_path / "checkpoints" / "run" / "step-2"
    broken.mkdir()
    previous = tmp_path / "outside.json"
    previous.write_text('{"state":"outside"}', encoding="utf-8")
    (broken / "status.json").hardlink_to(previous)
    assert checkpoints.next_step("run") == 3
    assert checkpoints.load_latest("run")["step"] == 1
    assert checkpoints.repository.scan("run").warnings[0]["code"] == "unsafe_step"
    with pytest.raises(ValueError):
        checkpoints.save("run", 2, "completed")
    assert previous.read_text(encoding="utf-8") == '{"state":"outside"}'


def test_checkpoint_publish_failure_preserves_previous_step(tmp_path, monkeypatch):
    from pathlib import Path

    checkpoints = CheckpointManager(tmp_path / "checkpoints")
    step_dir = checkpoints.save("run", 1, "running")

    def fail_replace(self, target):
        raise OSError("simulated disk write failure")

    monkeypatch.setattr(Path, "replace", fail_replace)
    with pytest.raises(OSError, match="simulated disk write failure"):
        checkpoints.save("run", 1, "completed")
    assert checkpoints.load("run", 1)["state"] == "running"
    assert [path.name for path in step_dir.iterdir()] == ["status.json"]


def test_latest_reads_only_newest_usable_checkpoint_and_audit_keeps_damage(tmp_path, monkeypatch):
    checkpoints = CheckpointManager(tmp_path)
    for step in range(1, 13):
        checkpoints.save("run", step, "running")
    (tmp_path / "run" / "step-12" / "status.json").write_bytes(b"\xff")
    reads = []
    original = checkpoints.repository.read

    def counted(task_id, step):
        reads.append(step)
        return original(task_id, step)

    monkeypatch.setattr(checkpoints.repository, "read", counted)
    assert checkpoints.load_latest("run")["step"] == 11
    assert reads == [12, 11]
    assert checkpoints.next_step("run") == 13
    assert not CheckpointVerifier(tmp_path).verify("run")["structurally_complete"]


def test_sparse_steps_report_bounded_preview_and_exact_count(tmp_path):
    checkpoints = CheckpointManager(tmp_path)
    checkpoints.save("run", 2, "running")
    checkpoints.save("run", 10**10, "completed")
    report = CheckpointVerifier(tmp_path).verify("run")
    assert not report["structurally_complete"]
    assert report["missing_step_count"] == 10**10 - 2
    assert len(report["missing_steps"]) == 1000
    assert report["missing_steps"][:3] == [1, 3, 4]
    assert report["missing_steps_truncated"]


def test_corrupt_stage_cannot_be_overwritten_or_reported_as_success(tmp_path):
    checkpoints = CheckpointManager(tmp_path)
    monitor = AgentPerformanceMonitor(tmp_path / "performance.jsonl")
    runtime = HarnessRuntime(checkpoints, monitor)
    run = runtime.begin(task="example", entrypoint="cli", agent_mode="single")
    broken = tmp_path / run.run_id / "step-1" / "status.json"
    broken.write_bytes(b"{")
    with pytest.raises(RuntimeError, match="verification failed"):
        runtime.finalize(run, status="success")
    assert broken.read_bytes() == b"{"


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
