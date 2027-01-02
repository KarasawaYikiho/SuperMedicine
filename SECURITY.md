# Security policy

This policy applies to **Beta0.6.10**.

## Report a problem

Request a private channel from the project maintainers before sharing sensitive details. Include the version, operating system, entry point, expected behavior and a minimal reproduction using synthetic data. Remove all identifiers, credentials, private addresses and workspace paths from reports and screenshots.

If a credential was exposed, revoke it at the provider and replace the saved value. Check backups and exported conversations for copies.

## Protect your work

- Keep local databases, backups, downloaded originals and exported notes in directories accessible to authorized users. Windows protects saved model keys with user-scoped DPAPI. On other platforms saved keys are local plaintext. Prefer process environment variables on shared machines.
- Use the exact loopback address printed at startup. Keep the local HTTP service on the same computer. The request header and origin checks protect against cross-site requests. Other processes running under your account can still access local services.
- Check the model address and any reverse proxy destination before sending material. Online lookup sends a query or identifier. Model requests can include source text and prior turns. Automatic compaction may send earlier turns in a separate request.
- Review an imported script and its dependencies before granting execution. The interpreter runs with your operating-system permissions. A temporary working directory and an execution timeout do not restrict file or network access.
- Grant host adapters the minimum project directory, file or command required for one call. Keep application path grants, model consent and script execution approvals separate.

[Installation and backups](docs/guides/INSTALL.md) · [Adapter permissions](adapters/README.md)
