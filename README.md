# SuperMedicine

SuperMedicine is a local-first assistant for medical-research workflows. The
Desktop GUI and OpenTUI are the primary interactive products; the CLI and Web
API provide supported automation, integration, and parity surfaces.

<!-- BEGIN GENERATED: release-metadata -->
Current release: **0.5.0b0**
<!-- END GENERATED: release-metadata -->

Release series: **Beta0.5.0**

中文说明：[README.zh-CN.md](README.zh-CN.md)

<a id="product"></a>
## Product

Stable user-facing capabilities must be visible and operable in both the
Desktop GUI and OpenTUI. OpenCode, Claude Code, and Multi-Agent execution are
optional integration paths rather than prerequisites.

The supported capability set includes:

- workspace, paper, experiment, experience, and log workflows;
- local and configured-provider LLM execution;
- required local RAG retrieval and required Harness lifecycle checks;
- optional Alpha/Beta/Gamma/Delta Multi-Agent execution with checkpoints;
- canonical permission policy, audit, redaction, and path safety;
- CLI, OpenTUI, Web, Desktop, Standalone, OpenCode, and Claude Code surfaces;
- Wheel, sdist, three Windows executables, and a versioned Release ZIP.

The complete machine-readable capability inventory is
[`feature_manifest.json`](feature_manifest.json).

<a id="safety"></a>
## Safety

SuperMedicine supports research work; it does not provide clinical advice,
diagnoses, or treatment decisions. A qualified person must review generated
claims, citations, statistics, figures, and code before use. The citation
formatter checks reference metadata, not whether a source supports a claim.
Protein structure prediction is not a built-in capability of this release.

Harness and RAG are mandatory, enabled by default, and fail closed when their
required runtime state is missing, damaged, or unwritable. Multi-Agent is
optional: disabled runs use the single-agent path; enabled runs preserve all
four workflow roles and checkpoint resume. These roles are not four independent
LLM reviewers and do not certify the final generated answer.

Do not commit API keys, patient data, private endpoints, permission audit logs,
or user workspaces.

<a id="install"></a>
## Install

Prerequisites:

- Python 3.10–3.13;
- Node.js/npm for OpenTUI dependencies;
- Bun for the real OpenTUI runtime.

```bash
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m pip install -e .
python install.py
```

Ordinary users run `python install.py` with no flags and select an installation
directory; the installer completes the default setup automatically. Configure
LLM providers later in the GUI or TUI. Advanced automation / CI may use
explicit flags and a staged release payload. The
[installation guide](docs/guides/INSTALL.md) documents source and archive
installation, `SuperMedicineInstaller.exe`, `dist/SuperMedicine.exe`,
`--extract-release-to`, `--release-exe`, `--exe-dry-run`, and recovery.

Run `python uninstall_entry.py --dry-run` to preview uninstall. A normal
uninstall asks for confirmation and preserves research workspaces and runtime
data; deleting user data requires a separate opt-in.

OpenTUI uses `@opentui/core@0.4.3`:

```bash
npm ci
npm run opentui:smoke
```

The JavaScript runtime defaults to Bun. Advanced diagnosis may set
`SUPERMEDICINE_OPENTUI_JS_RUNTIME` to the supported runtime executable.

<a id="quickstart"></a>
## Quickstart

```bash
supermedicine --help
supermedicine llm add openai --base-url https://api.openai.com/v1 \
  --api-key-env OPENAI_API_KEY --model gpt-4o-mini --set-current
supermedicine workspace init --workspace demo
supermedicine run "Summarize the evidence" --workspace demo
supermedicine tui
supermedicine web
```

Set `OPENAI_API_KEY` in the environment of the process before running this example.
`--api-key-env` stores the variable name instead of the key. The installer and
`supermedicine init` also accept `SM_LLM_PROVIDER`, `SM_LLM_BASE_URL`,
`SM_LLM_API_KEY` and `SM_LLM_MODEL` as setup inputs. For runtime provider
settings and generation limits, see [Getting started](docs/guides/getting-started.md).

File access modes are `conservative`, `sandbox`, and `full`. Full access requires
explicit confirmation. Use `supermedicine permission status` to inspect the
current mode and `supermedicine permission --help` to see available commands.

<a id="documentation"></a>
## Documentation

- [Documentation index](docs/README.md)
- [Installation](docs/guides/INSTALL.md)
- [Getting started](docs/guides/getting-started.md)
- [Web and desktop UI (Chinese)](docs/guides/WEB.md)
- [Architecture](docs/architecture/ARCHITECTURE.md)
- [Runtime pipeline](docs/architecture/runtime-pipeline.md)
- [Release architecture](docs/architecture/release-architecture.md)
- [Quality gates](docs/maintainers/quality-gates.md)
- [CI workflows](docs/maintainers/ci-workflows.md)
- [Security policy](SECURITY.md)
- [Contributing](CONTRIBUTING.md)
- [Changelog](CHANGELOG.md)

Maintainers can run the following local validation:

```bash
python scripts/maintainers/check_docs.py
python scripts/maintainers/sync_release_metadata.py --check
python -m ruff check --select=E,F,W --ignore=E501 .
python -m mypy core permission cli plugins agents adapters installer
python -m pytest tests -q --tb=short
```

<a id="license"></a>
## License

SuperMedicine is released under the MIT License. Bundled dependency notices are
in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
