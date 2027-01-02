# Contributing to SuperMedicine

Start with the [architecture](docs/architecture/ARCHITECTURE.md) and locate the public behavior in the [capability inventory](feature_manifest.json). Reproduce the issue with synthetic data in an isolated checkout. Keep local settings, large archives and personal research outside the change.

## Set up the workspace

Install [rustup](https://rustup.rs/), Git, a native linker and the development tools for your platform. The toolchain file selects Rust, Clippy, rustfmt and the WebAssembly target. The local browser regression uses Chrome in headless mode.

```sh
cargo fetch --locked
cargo run --locked -p supermedicine-xtask -- verify
cargo test --locked --workspace --all-features --all-targets
```

Use [the complete checks](docs/maintainers/quality-gates.md) for changes crossing multiple clients. Install Python and R if you are testing imported tools.

## Make one behavior consistent

- Keep data validation, permissions and storage in a shared Rust service. Add the UI behavior in `web-ui` or the terminal client. The browser bindings are generated during compilation.
- Preserve workspace identity across asynchronous changes. Exercise cancellation, stale revisions and repeated submissions alongside successful requests.
- Keep prompts, keys and file paths out of diagnostic output. Use `[LEVEL]EVENT_NAME: message` for logs. Preserve Chinese labels, product names, commands and standard abbreviations. Use PascalCase for English interface phrases.
- Add a regression test that observes the public result. Document changes to commands and inputs. Register new guides in [the document manifest](docs/manifest.yaml).

## Submit a change

Describe the previous behavior, the fix, the platforms tested and any remaining uncertainty. Identify migrations and new permissions explicitly. Attach synthetic screenshots or examples when they help reviewers reproduce a visual change. Report security issues through the [security policy](SECURITY.md).
