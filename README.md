# SuperMedicine

[简体中文](README.zh-CN.md) · [Install](docs/guides/INSTALL.md) · [First workspace](docs/guides/getting-started.md) · [Changes](CHANGELOG.md)

<!-- BEGIN GENERATED: release-metadata -->
Current release: **0.5.0b0**
<!-- END GENERATED: release-metadata -->

Release series: **Beta0.5.0**

<a id="product"></a>
## From paper to evidence

Keep a local library for each research project. Import a paper, search its text and check the cited pages before using an answer. You can also record reviewed notes, run statistical tools and prepare figures and references.

| Interface | Best for |
| --- | --- |
| Windows desktop | Import papers and inspect results in one window |
| OpenTUI | Keyboard-driven work with the same services |
| CLI and Web API | Reproducible commands and integrations |

Harness checks and local retrieval (RAG) are required. Four-role workflows with checkpoints, OpenCode and Claude Code are optional. See the [capability inventory](feature_manifest.json).

<a id="safety"></a>
## Before you import

Research support only, not clinical advice. Review calculations and citations against the original sources. **Local retrieval does not mean local generation:** a remote model may receive questions and excerpts. Use approved data and endpoints. Never commit keys or workspaces.

<a id="install"></a>
## Install

**Windows ZIP:** verify the checksum, extract the whole archive, run `SuperMedicineInstaller.exe` and choose a separate folder. Launch `SuperMedicineGUI.exe` **in that folder**. For PowerShell commands there, replace `supermedicine` with `.\dist\SuperMedicine.exe`.

**Source:** use Python 3.10–3.13 in a virtual environment.

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m pip install -e .
supermedicine status
```

Use `supermedicine web` for the browser UI. For OpenTUI from source, install Bun, run `npm ci` in the project and start `supermedicine tui`. If Bun is outside PATH, set `SUPERMEDICINE_OPENTUI_JS_RUNTIME` to its executable. See [desktop setup, updates and removal](docs/guides/INSTALL.md).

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

[MIT](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
