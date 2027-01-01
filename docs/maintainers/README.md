# Maintaining SuperMedicine

Check the working tree and staged changes first. Use the following pages to trace a change from the user interface to the check that protects it.

| Question | Start here |
| --- | --- |
| Which files implement the behavior? | [Repository map](repository-map.md) |
| Which commands and clients call it? | [Entrypoints](entrypoints.md) |
| Which public capabilities depend on it? | [Feature parity](feature-parity.md) |
| How do I reproduce the check? | [Quality checks](quality-gates.md) |
| Which run tested this commit? | [CI workflows](ci-workflows.md) |
| Which bytes reach the release page? | [Release architecture](../architecture/release-architecture.md) |

For a change that crosses both runtimes, follow each entrypoint separately and test each storage boundary with synthetic data. Record the revision, operating system, checks run and remaining gaps in the review.

[Contributor setup](../../CONTRIBUTING.md) · [Architecture](../architecture/README.md) · [User guides](../README.md)
