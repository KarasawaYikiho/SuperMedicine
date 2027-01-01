# Feature contract

[feature_manifest.json](../../feature_manifest.json) inventories behavior across both editions. Start with the action a user can take, then trace the relevant [entrypoints](entrypoints.md) through the service to the visible result.

| Field | What to verify |
| --- | --- |
| `feature_id` | A unique, stable identifier for the same capability over time |
| `category` | The product area responsible for the operation |
| `entrypoint` | A reachable command, interface or action |
| `expected_result` | The result the user can observe, including failure when applicable |

Keep `baseline_feature_ids` intact and retain each baseline ID in the current inventory. Give new capabilities new IDs. Keep test names and source paths out of the behavioral description.

## Review a migration

1. Reproduce the original action with a clean workspace and a representative input. Record the output, persisted state and errors for invalid input or denied access.
2. Exercise the replacement through its public interface. Compare workspace scope, recovery, data formats and permission checks as well as the successful result.
3. Keep the compatibility path available for behavior the replacement does not cover. Examples include legacy sessions, platform adapters, Python and R scripts, directory permissions, the WebSocket bridge and component installation. Native static templates support reviewed instructions and data.
4. Add regression coverage in the affected domain. For shared frontend changes, verify the runtime selector and both server responses.

## Check runtime requirements

RAG and Harness are required and enabled by default. Verify that an unavailable required capability stops the affected task. Test optional Delta, Alpha, Beta and Gamma collaboration separately from the default single-agent path.

```sh
python -m pytest tests/test_feature_manifest.py tests/test_runtime_capabilities.py tests/test_agents.py -q
```

Use the [quality gates](quality-gates.md) for changes that cross runtimes, packaged resources or distribution formats.
