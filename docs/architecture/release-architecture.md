# How a release is assembled

`pyproject.toml` owns the package version. The public Beta label names the download; the archive root uses the Python version. Check all mirrors before building.

| Delivery | Contents | Acceptance check |
| --- | --- | --- |
| sdist → Wheel | Python modules, runtime resources, adapter documents, CLI and desktop launchers | Install with dependencies into an empty target; run outside the checkout |
| Windows application | `dist/SuperMedicine.exe` and `SuperMedicineGUI.exe` | Run `tui --dry-run` and GUI `--self-test` |
| Windows installer | `SuperMedicineInstaller.exe` with a staged payload and component manifest | Run `--self-test`; install, update and remove in an isolated directory |
| ZIP | Executables, sibling installer package, resources and documentation | Verify SHA-256, source commit and layout, then test extracted files |

## What a push does

A successful CI push to `master` can start Release verification. **It does not publish.** Publishing requires a matching Beta tag on the verified commit. Never move a tag to retry a build.

Build jobs read the repository. Only the publication job needs `contents: write`. It consumes the verified artifact, checks draft assets and then publishes. An existing public release is reusable only when its assets match; never overwrite different bytes.

[Workflow triggers](../maintainers/ci-workflows.md) · [Install and remove](../guides/INSTALL.md)
