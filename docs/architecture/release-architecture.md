# Release architecture

## Version and filenames

Edit `project.version` in `pyproject.toml`, run `python scripts/maintainers/sync_release_metadata.py --write` and review the diff. Add a single matching section to [CHANGELOG.md](../../CHANGELOG.md). The release notes come from that section in the selected Git commit.

| Surface | Example |
| --- | --- |
| Python, installation manifest and adapter | `0.6.0b0` |
| Rust manifest and local lockfile entry | `0.6.0-beta.0` |
| HTTP API version | `0.6.0` |
| Git tag and Release title | `Beta0.6.0` and `Beta 0.6.0` |
| Windows download | `SuperMedicine.Beta0.6.0.zip` |
| Extracted directory | `SuperMedicine v0.6.0b0` |

The GitHub Release is public with `prerelease: false`, following the historical Beta convention. The release page also carries the ZIP checksum and `verification.json`.

## From a commit to a Windows download

The [Release workflow](../maintainers/ci-workflows.md#release-triggers) validates the version, commit and changelog before dispatching two Windows jobs. Both check out the same commit.

| Job | Output and checks |
| --- | --- |
| `native` | Tests the locked Rust dependency graph and builds `SuperMedicineNative.exe`. Records the SHA-256 of the tested output. |
| `compatibility` | Checks the CLI and Web service, runs the GUI self-test, then tests installation, update and removal in a temporary directory. Produces `dist/SuperMedicine.exe`, `SuperMedicineGUI.exe` and `SuperMedicineInstaller.exe`. |
| `packaging-smoke` | Downloads the two artifacts by ID. Assembles one ZIP with the application files, licenses and third-party sources. Verifies it before extraction, compares the native executable digest, then checks the extracted CLI, Web service and GUI. |

The Python Wheel follows a separate path. CI builds it from the source distribution and installs it with dependencies into an empty directory. See [distribution checks](../maintainers/quality-gates.md#distribution).

## Verification and publication

A Linux job downloads the Windows archive by ID, checks its SHA-256 and compares the shipped resources with the Git tree. It records the source SHA, tag, member list and digests in `verification.json`. Publication consumes that verified artifact by ID and repeats the checks against the tag.

Only the publication job can write repository contents. It checks the remote tag, creates a draft, uploads the three files, verifies their names and digests, publishes and reads the result back. A retry accepts an identical public release. A conflicting release, a draft left by a failed run or a moved tag stops publication for review.

[Install and update](../guides/INSTALL.md) · [Third-party sources](../../THIRD_PARTY_NOTICES.md)
