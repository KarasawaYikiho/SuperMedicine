# How a release is assembled

`pyproject.toml` owns the package version. The public tag names the download. Stable Python and Rust versions match the tag without its leading `v`. Check all mirrors before building.

| Delivery | Contents | Acceptance check |
| --- | --- | --- |
| sdist → Wheel | Python modules, runtime resources, adapter documents, CLI and desktop launchers | Install with dependencies into an empty target; run outside the checkout |
| Windows native app | `SuperMedicineNative.exe` and `NATIVE_NOTICES.txt` | Test with locked Rust dependencies and exercise the extracted CLI and Web service |
| Windows compatibility application | `dist/SuperMedicine.exe` and `SuperMedicineGUI.exe` | Run `tui --dry-run` and GUI `--self-test` |
| Windows installer | `SuperMedicineInstaller.exe` with a staged payload and component manifest | Run `--self-test`; install, update and remove in an isolated directory |
| ZIP | Executables, sibling installer package, resources and documentation | Verify SHA-256, source commit and layout, then test extracted files |

## Native distribution

The ZIP contains the portable Rust app alongside the compatibility installer. Only the compatibility edition uses the Python Wheel and component installer. The native build uses the checked-out Rust lockfile and embeds its license notices. Windows tests compare the extracted binary with the build output and check startup, temporary installation, update, removal, library isolation and model requests on loopback. Record interactive Windows desktop and WebView2 checks separately.

## What a push does

A successful CI push to `master` can start Release verification. **It does not publish.** Publishing requires a matching version tag on the verified commit. Never move a tag to retry a build.

Archive verification reads the selected Git commit, compares the inventory and bytes of all distributed source files and resources, and checks the archive digest. The four generated executables have separate Windows smoke checks. A checksum alone cannot establish which source files were shipped.

Build jobs read the repository. Only the publication job needs `contents: write`. It consumes the verified artifact, checks draft assets and then publishes. An existing public release is reusable only when its assets match. Never overwrite different bytes.

[Workflow triggers](../maintainers/ci-workflows.md) · [Install and remove](../guides/INSTALL.md)
