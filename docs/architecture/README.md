# Architecture guide

SuperMedicine has two runtimes. The Rust application and the Python compatibility edition share browser assets and maintain separate data stores. Start with the runtime that handled the request.

| Task | Read |
| --- | --- |
| Decide where to enforce a rule or store data | [System boundaries](ARCHITECTURE.md) |
| Trace a question from the reader to an answer | [Task execution](runtime-pipeline.md) |
| Locate a command, application service or plugin | [Entrypoints](../maintainers/entrypoints.md) and [repository map](../maintainers/repository-map.md) |
| Check which files ship and how they are verified | [Packaging and publication](release-architecture.md) |
| Confirm a change preserves existing behavior | [Feature contract](../maintainers/feature-parity.md) and [quality gates](../maintainers/quality-gates.md) |

For setup, migration or removal, follow the [installation guide](../guides/INSTALL.md).
