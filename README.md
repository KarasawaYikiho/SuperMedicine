# SuperMedicine

[简体中文](README.zh-CN.md) · [Install](docs/guides/INSTALL.md) · [First workspace](docs/guides/getting-started.md) · [Changes](CHANGELOG.md)

<!-- BEGIN GENERATED: release-metadata -->
Current release **[v0.6.0](https://github.com/KarasawaYikiho/SuperMedicine/releases/tag/v0.6.0)**
<!-- END GENERATED: release-metadata -->

**Native Windows app** — Verify and extract the ZIP, then open `SuperMedicineNative.exe`. The Rust desktop app, local Web app, terminal and CLI share a library separate from your Python workspaces. Back up your existing project before [importing its library](docs/guides/INSTALL.md#native).

<a id="product"></a>
## Research workspaces

Each project has a local library. Import papers, search the full text and open the cited pages to check an answer. You can also save notes, analyze data, plot figures and format references.

Open a paper title in the library to [read and chat side by side](docs/guides/WEB.md#论文阅读器). Ask about the paper or a selected passage, then follow a citation back to the source page.

The [study records](docs/guides/INSTALL.md#study-records) catalog covers flow cytometry, histopathology, single-cell studies, drug response and other oncology research. Both desktop and Web can open and export JSON records. The native edition also saves and searches them by workspace.

| Interface | Best for |
| --- | --- |
| Windows desktop | Import papers and inspect results in one window |
| OpenTUI | Keyboard-driven work with the same services |
| CLI and Web API | Reproducible commands and integrations |

Harness checks and local retrieval (RAG) are required. Four-role workflows with checkpoints, OpenCode and Claude Code are optional. See the [capability inventory](feature_manifest.json).

<a id="safety"></a>
## Data sharing

Search runs locally by default. When you use a remote model, the provider receives your question and matching excerpts. Check the destination and your permission to share the material first. Keep keys and workspaces out of version control.

<a id="install"></a>
## Install

**Windows compatibility edition** — Verify the checksum, extract the whole archive, run `SuperMedicineInstaller.exe` and choose a separate folder. Launch `SuperMedicineGUI.exe` **in that folder**. For PowerShell commands there, replace `supermedicine` with `.\dist\SuperMedicine.exe`.

**Source:** use Python 3.10–3.13 in a virtual environment.

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m pip install -e .
supermedicine status
```

Use `supermedicine web` for the browser UI. For OpenTUI from source, install Node.js 26.4.0 or later with npm and Bun 1.3.14 or later. Run `npm ci --ignore-scripts` in the project and start `supermedicine tui`. If Bun is outside PATH, set `SUPERMEDICINE_OPENTUI_JS_RUNTIME` to its executable. See [desktop setup, updates and removal](docs/guides/INSTALL.md).

<a id="quickstart"></a>
## Try it without a model key

Create a workspace and import a text-bearing PDF. Replace `paper.pdf` with your file.

```sh
supermedicine workspace init --workspace demo
supermedicine paper import ./paper.pdf --workspace demo
supermedicine paper list --workspace demo
```

Check the indexing status. Then [configure a provider](docs/guides/getting-started.md) and ask a question in the same workspace. Use `supermedicine diagnose` if setup fails.

<a id="documentation"></a>
## Documentation

[Guides and examples](docs/README.md) · [Architecture](docs/architecture/ARCHITECTURE.md) · [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md)

<a id="license"></a>
## License

[MITNC-1.0 · MIT + NO CLAUDE](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
