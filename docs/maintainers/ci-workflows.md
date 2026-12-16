# Reading CI results

Check the run's **commit SHA**, not just the branch name. The stable summaries for branch protection are `CI / Required Gate` and `OpenTUI / Required Gate`.

| Workflow | What a green run establishes |
| --- | --- |
| `ci.yml` | Applicable documentation, Python, platform and clean Wheel checks passed |
| `opentui.yml` | Applicable Bun/OpenTUI smoke and renderer checks passed on Linux and Windows |
| `package-smoke.yml` | Selected Windows packaging checks passed without publishing |
| `nightly.yml` | Scheduled compatibility matrix across three OS families and Python 3.10–3.13 |
| `release.yml` | Version and source identity, release tests and artifact verification; publication only on an eligible tag |

A path-filtered summary can report a successful no-op. Inspect jobs before claiming that a particular matrix or binary ran. Reuse a running check for the same revision rather than pushing empty commits.

## Release triggers

- Successful `master` CI from a push: verify that run's source SHA without publishing.
- Manual dispatch: validation by default. Publishing requires an existing matching Beta tag and an explicit non-dry run.
- New Beta tag: validate tag, version and commit before building. Do not force-update an existing tag.

Keep reusable workflows read-only, bound their runtimes and isolate clean-install tests. [Artifact handoff and publication](../architecture/release-architecture.md)
