# Security policy

This policy applies to **Beta0.5.0**.

SuperMedicine supports research. It is not a medical device or a clinical decision system. A qualified human must verify sources, calculations, figures and conclusions before use.

## Report a problem

Open a GitHub issue labeled `security` with the affected version, impact and a minimal **sanitized** example. If details are sensitive, ask for a private channel first. Never attach patient information, keys, private endpoints, workspaces or unredacted logs.

Maintainers aim to acknowledge reports within **72 hours** and prioritize critical fixes within **7 days**.

## What the application controls

| Boundary | Behavior |
| --- | --- |
| Runtime | `PermissionEngine.check()` enforces policy. Denials take precedence. Prompt instructions do not grant access. |
| Full access | Requires confirmation. It relaxes application checks only; OS permissions, ACLs and UAC still apply. |
| Workspace | Select a workspace explicitly for scoped operations. Paper import copies local sources. External lookup and model calls can transmit data. |
| Generated files | Self-evolution starts with a preview; writing requires confirmation and path and policy checks. A command preview does **not** establish that a script is safe. |
| Integrations | OpenCode and Claude Code are optional. Their own settings and permissions remain separate from the standalone runtime. |

## Protect local data

- Keep `.supermedicine/config.yaml`, `workspaces/`, logs, backups and `.supermedicine/policies/audit.jsonl` private. Review the default rules in `.supermedicine/policies/default.yaml`.
- Prefer environment variables such as `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `OPENROUTER_API_KEY` or the variable named by `api_key_env`. Show only `<redacted>` in examples and screenshots.
- Review model endpoints before sending questions or excerpts. Confirm only summaries suitable for experience storage. Use the loopback Web interface on a trusted machine.
- Removing the program is not a data-erasure procedure. [Back up and remove it deliberately](docs/guides/INSTALL.md).
