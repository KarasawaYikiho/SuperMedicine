# Security policy

This policy applies to **Beta0.6.21**.

## Report a problem

Request a private channel from the project maintainers before sharing sensitive details. Include the version, operating system, entry point, expected behavior and a minimal reproduction using synthetic data. Remove all identifiers, credentials, private addresses and workspace paths from reports and screenshots.

If a credential was exposed, revoke it at the provider and replace the saved value. Check backups and exported conversations for copies.

## Protect your work

- Keep databases, backups, downloaded originals and notes in private directories. The [offline backup](docs/guides/INSTALL.md#backup) omits saved provider keys and local path permissions. Papers, notes, conversations and imported script snapshots retain their contents. Protect the backup and store its SHA-256 receipt separately.
- Windows uses user-scoped DPAPI for saved model keys. Linux and macOS use AES-256-GCM with a separate [private key file](docs/guides/INSTALL.md#model-keys). Keep it outside the data directory. On Unix, use `llm protect-legacy-keys` to migrate eligible plaintext entries, then check each provider. Rotate exposed keys and secure any older copies.
- A normal launch leaves environment credentials in memory. Use `init --import-llm-env` only when you want to save and select the complete provider profile. Keep credentials out of command arguments, shell history and screenshots.
- Use the exact address printed at startup. HTTP listens on loopback by default. Other processes running under your account can access local services.
- For [access from another device](docs/guides/INSTALL.md#https), bind one IP and use a trusted certificate and a random access key. Restrict both secret files to the service account. Everyone with the key can change or delete all workspaces and use the selected model. Separate trust groups need independent data directories and keys.
- A browser sign-out clears the current tab. To revoke access across devices, stop the server, replace the key file and restart. Keep the access key out of URLs, command arguments and logs.
- Check the model address and any reverse proxy destination before sending material. Online lookup sends a query or identifier. Model requests can include source text and prior turns. Automatic compaction may send earlier turns in a separate request.
- Review an imported script and its dependencies before granting execution. The interpreter runs with your operating-system permissions. A temporary working directory and an execution timeout do not restrict file or network access.
- Grant host adapters the minimum project directory, file or command required for one call. Keep application path grants, model consent and script execution approvals separate.

[Installation and backups](docs/guides/INSTALL.md) · [Adapter permissions](adapters/README.md)
