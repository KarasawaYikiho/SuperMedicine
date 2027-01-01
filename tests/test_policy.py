from __future__ import annotations

import pytest
import yaml

from permission.engine import PermissionEngine, PermissionPolicyLoadError
from permission.policy import PermissionPolicy, PermissionResult


def test_path_scope_matches_resolved_same_file_representation(tmp_path):
    target = tmp_path / "nested" / ".." / "nested" / "allowed.txt"
    resolved_target = target.resolve(strict=False)
    policy_data = {
        "agent_id": "test-agent",
        "role": "test",
        "permissions": {
            "allowed": [{"action": "tool_call", "scope": str(target)}],
            "denied": [],
        },
    }
    policy = PermissionPolicy.from_dict(policy_data)

    assert policy.check("tool_call", str(resolved_target)) == PermissionResult.ALLOWED


def test_resolved_path_scope_matches_raw_same_file_representation(tmp_path):
    target = tmp_path / "nested" / ".." / "nested" / "allowed.txt"
    resolved_target = target.resolve(strict=False)
    policy_data = {
        "agent_id": "test-agent",
        "role": "test",
        "permissions": {
            "allowed": [{"action": "tool_call", "scope": str(resolved_target)}],
            "denied": [],
        },
    }
    policy = PermissionPolicy.from_dict(policy_data)

    assert policy.check("tool_call", str(target)) == PermissionResult.ALLOWED


def test_path_scope_does_not_match_different_normalized_file(tmp_path):
    target = tmp_path / "nested" / "allowed.txt"
    different = tmp_path / "nested" / "allowed.txt.bak"
    policy_data = {
        "agent_id": "test-agent",
        "role": "test",
        "permissions": {
            "allowed": [{"action": "tool_call", "scope": str(target)}],
            "denied": [],
        },
    }
    policy = PermissionPolicy.from_dict(policy_data)

    assert policy.check("tool_call", str(different)) == PermissionResult.DENIED


def test_load_policy_from_dict_preserves_identity_and_role():
    policy_data = {
        "agent_id": "test-agent",
        "role": "retrieval",
        "security_level": "restricted",
        "permissions": {
            "allowed": [{"action": "rag.query", "scope": "projects/*"}],
            "denied": [{"action": "tool.execute", "scope": "*"}],
            "hard_limits": {
                "max_file_size": "10MB",
                "max_execution_time": "300s",
                "network_access": False,
            },
        },
    }
    policy = PermissionPolicy.from_dict(policy_data)

    assert policy.agent_id == "test-agent"
    assert policy.role == "retrieval"
    assert policy.hard_limits.max_file_size == 10_000_000
    assert policy.hard_limits.max_execution_time == 300
    assert not policy.hard_limits.network_access
    assert policy_data["permissions"]["hard_limits"]["max_file_size"] == "10MB"


@pytest.mark.parametrize(
    ("field", "setting", "limit"),
    [
        ("max_file_size", "10MB", 10_000_000),
        ("max_execution_time", "300s", 300),
        ("max_memory", "2MiB", 2 * 1024**2),
        ("max_memory", 100, 100),
    ],
)
def test_policy_engine_enforces_normalized_limits(tmp_path, field, setting, limit):
    policy = {
        "agent_id": "reader",
        "role": "retrieval",
        "permissions": {
            "allowed": [{"action": "read", "scope": "*"}],
            "hard_limits": {field: setting},
        },
    }
    (tmp_path / "policy.yaml").write_text(yaml.safe_dump(policy), encoding="utf-8")
    audit = tmp_path / "audit.jsonl"
    engine = PermissionEngine(tmp_path, audit)
    assert engine.check("reader", "read", "file", {field: limit}) == PermissionResult.ALLOWED
    assert engine.check("reader", "read", "file", {field: limit + 1}) == PermissionResult.DENIED
    assert f"hard_limit_exceeded:{field}:{limit + 1}>{limit}" in audit.read_text(encoding="utf-8")


@pytest.mark.parametrize(
    ("field", "setting"),
    [
        ("max_file_size", "10s"),
        ("max_memory", "5GB extra"),
        ("max_memory", "-2MB"),
        ("max_memory", "1.5MB"),
        ("max_execution_time", "10MB"),
        ("max_execution_time", "300"),
        ("max_execution_time", False),
        ("max_file_size", -1),
    ],
)
def test_policy_engine_rejects_malformed_or_mismatched_units(tmp_path, field, setting):
    policy = {
        "agent_id": "reader", "role": "retrieval",
        "permissions": {"hard_limits": {field: setting}},
    }
    (tmp_path / "policy.yaml").write_text(yaml.safe_dump(policy), encoding="utf-8")
    with pytest.raises(PermissionPolicyLoadError, match=field):
        PermissionEngine(tmp_path, tmp_path / "audit.jsonl")


@pytest.mark.parametrize(
    ("policy_data", "action", "resource", "expected"),
    [
        (
            {
                "agent_id": "test-agent",
                "role": "retrieval",
                "permissions": {
                    "allowed": [{"action": "rag.query", "scope": "projects/*"}],
                    "denied": [],
                },
            },
            "rag.query",
            "projects/current",
            PermissionResult.ALLOWED,
        ),
        (
            {
                "agent_id": "test-agent",
                "role": "retrieval",
                "permissions": {
                    "allowed": [{"action": "rag.query", "scope": "projects/*"}],
                    "denied": [{"action": "tool.execute", "scope": "*"}],
                },
            },
            "tool.execute",
            "python/stats",
            PermissionResult.DENIED,
        ),
        (
            {
                "agent_id": "test-agent",
                "role": "retrieval",
                "permissions": {
                    "allowed": [{"action": "rag.query", "scope": "projects/*"}],
                    "denied": [],
                },
            },
            "config.modify",
            "system",
            PermissionResult.DENIED,
        ),
        (
            {
                "agent_id": "test-agent",
                "role": "test",
                "permissions": {
                    "allowed": [{"action": "tool.execute", "scope": "python/*"}],
                    "denied": [{"action": "tool.execute", "scope": "*"}],
                },
            },
            "tool.execute",
            "python/stats",
            PermissionResult.DENIED,
        ),
    ],
)
def test_permission_policy_check_decisions(policy_data, action, resource, expected):
    policy = PermissionPolicy.from_dict(policy_data)

    assert policy.check(action, resource) == expected
