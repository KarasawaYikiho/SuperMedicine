# Security policy

This policy applies to **Beta0.6.2**.

## Report a vulnerability

For sensitive reports, request a private channel from the maintainers before sharing details. For a public report, open a GitHub issue labeled `security`. Include the affected version, operating system, entrypoint, impact and the smallest synthetic example that reproduces the problem.

Remove patient data, keys, endpoints and workspace paths from screenshots and logs. If a key was exposed, revoke it with the provider and replace it locally. Maintainers aim to acknowledge reports within 72 hours and prioritize critical fixes within seven days.

## Protect a workspace

- **Local files.** Restrict access to project directories, databases, logs, backups and `.supermedicine/`. The compatibility runtime records policy decisions in `.supermedicine/policies/audit.jsonl`.
- **Remote services.** Check the provider and destination before authorizing a request. Literature searches send queries. Model requests can include selected passages, retrieved evidence, earlier messages and a summary. Automatic compaction can send older turns to the authorized model in a separate request. Check where a local proxy forwards data. Treat conversation cursors as private and review exported transcripts before sharing them.
- **Credentials.** Where supported, configure `api_key_env` with an environment variable such as `OPENAI_API_KEY`. Redact the value in diagnostics.
- **Generated files.** Review the preview, destination and permissions before saving. Full access still respects operating-system permissions, ACLs and UAC.
- **Integrations.** Review OpenCode and Claude Code permissions separately. The Python runtime evaluates policy in `PermissionEngine.check()` and gives denials precedence.

[Back up your data before removing the application](docs/guides/INSTALL.md). Uninstallation preserves user data. Review retained copies separately when retiring a machine.
