# Feature contract

[feature_manifest.json](../../feature_manifest.json) describes **observable behavior**, not the current file layout.

The manifest covers the whole product during migration. A native route with the same name still needs behavior and error-path checks. Legacy sessions, third-party host adapters, external Python/R scripts, mutable directory permissions, the WebSocket bridge and the component distribution remain compatibility contracts. Preserve them until their replacements pass the same acceptance cases. Native static templates require human review and do not install executable code.

| Field | Review question |
| --- | --- |
| `feature_id` | Does this stable ID still mean the same thing? |
| `category` | Which product surface owns it? |
| `entrypoint` | Can someone reach it? |
| `expected_result` | What success or failure can they observe? |

Keep `baseline_feature_ids` unchanged. Current IDs must be unique and contain every baseline ID. Add capabilities rather than recycling IDs; cover behavior in domain tests, not test names in the manifest.

- RAG and Harness are required, enabled by default and fail closed.
- Delta, Alpha, Beta and Gamma remain available as optional internal roles.

```sh
python -m pytest tests/test_feature_manifest.py tests/test_runtime_capabilities.py tests/test_agents.py -q
```

For changes across surfaces, also run the [full checks](quality-gates.md).
