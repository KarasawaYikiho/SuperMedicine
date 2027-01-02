# Distribution and publication

## Identity

A package version of `X.Y.Z-beta.0` maps to the tag `BetaX.Y.Z`, the title `Beta X.Y.Z` and the file `SuperMedicine.BetaX.Y.Z.zip`. The archive root is `SuperMedicine vX.Y.Zb0`. The release checker compares the product manifests, lockfile, adapter version, documentation and changelog with the checked-out commit.

## Windows build

The Windows job compiles all application binaries in release mode. Rust checks the PE architecture and subsystem before writing the archive.

| Archive entry | Purpose |
| --- | --- |
| `SuperMedicine.exe` | CLI, local HTTP service and terminal |
| `SuperMedicineNative.exe` | Byte-identical compatibility entry for existing shortcuts |
| `SuperMedicineGUI.exe` | Windowed desktop application |
| `SuperMedicineInstaller.exe` | Installation, update, removal and self-test |
| `supermedicine-adapter.exe` | Standalone host adapter endpoint |

Documentation, licenses, the capability inventory, adapter metadata, brand assets and the importable tools are selected from the commit's Git tree. The writer reads the corresponding blobs directly. Local workspaces, caches and untracked files never enter the resource list.

## Verification

The Windows builder checks archive member names, compression, sizes, PE headers, hashes and original Git blobs. It extracts every verified member under the versioned folder and asks the CLI to scan the included tool manifests without running scripts. It runs CLI, GUI and installer self-tests, checks the terminal and adapter, then verifies installation, repeat installation and registered component diagnostics in a Unicode path. Removal must preserve an unrelated file.

All five extracted programs must report the exact Cargo package version with `--version`. The workflow stores the ZIP, its SHA-256 receipt and `verification.json` in one artifact. A separate Ubuntu job downloads the artifact by ID, recalculates the inventory and hashes against the same commit and compares the report. This job never executes the downloaded Windows programs.

## Publication

After a successful push to `master`, the Release workflow checks that CI ran in the same repository and tested the current default-branch commit. The read-only preview retrieves the Windows artifact by ID from that CI run, validates the release notes and checks the archive against the source again. If only failed jobs were rerun, the archive may come from an earlier attempt of the same run.

Manual dispatch runs the checks without publishing. Publication requires a new, non-forced matching Beta tag push in the upstream repository and a successful CI gate for that tag. The only job with write permission downloads the verified artifact by ID and validates it again. It builds only the publishing tool.

Before creating a draft, the publisher checks the remote tag and existing releases. The comparison link uses the highest earlier Beta version in the commit history with a published, non-prerelease GitHub Release. Offline notes omit the link. The publisher verifies the uploaded asset names and digests, checks the tag again, publishes the draft and reads back the resulting release. A matching published release is idempotent. A conflicting release, duplicate entry or existing draft stops publication for manual review.

[CI workflow ownership](../maintainers/ci-workflows.md) · [Quality checks](../maintainers/quality-gates.md)
