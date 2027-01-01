# SuperMedicine

[简体中文](README.zh-CN.md) · [Installation](docs/guides/INSTALL.md) · [Changelog](CHANGELOG.md)

<!-- BEGIN GENERATED: release-metadata -->
Source version **Beta0.6.2** · [Downloads](https://github.com/KarasawaYikiho/SuperMedicine/releases)
<!-- END GENERATED: release-metadata -->

<a id="product"></a>
## Research workspaces

SuperMedicine keeps papers, notes and analysis tools together by project. Read a paper beside a conversation about it, select a passage to ask a question, then follow the citation back to the page. Local reading and search work without a model key.

| Choose an edition | Where to start |
| --- | --- |
| **Rust** for a portable Windows app, built-in statistics, figures and a searchable [study record archive](docs/guides/INSTALL.md#study-records) | Open `SuperMedicineNative.exe` in the extracted ZIP. |
| **Python** for an existing project, OpenTUI, Python/R tools or host integrations | Run `SuperMedicineInstaller.exe`. Open `SuperMedicineGUI.exe` in the installation folder. |

The editions use separate data stores. Back up your project before [importing its library into Rust](docs/guides/INSTALL.md#native). Changes in one copy stay there.

Set theme colors, a local background image and its opacity in **设置 → 外观**. In the terminal UI, press Ctrl+T for colors and background controls.

<a id="safety"></a>
## Data sharing

Check the model and its address before sending a question. The provider receives the question, evidence and conversation context. At 80% of the history budget, automatic compaction can make an extra model call. Use `/context` to inspect the summary or turn it off. For local models and reverse proxies, set `BaseURL` in model settings. Online searches send terms to the selected literature service.

<a id="install"></a>
## Install

**Windows** — Download the application ZIP and its `.sha256` file from the same release. [Verify the checksum](docs/guides/INSTALL.md#verify), extract the entire ZIP and use the table above. Both desktop apps require Microsoft Edge WebView2.

**Python source** — In a Python 3.10–3.13 virtual environment, run the following commands.

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m pip install -e .
supermedicine web
```

Open <http://127.0.0.1:8000>. To use OpenTUI from source, install Node.js 26.4.0+ and Bun 1.3.14+, run `npm ci --ignore-scripts` in the repository, then `supermedicine tui`. If Bun is outside PATH, set `SUPERMEDICINE_OPENTUI_JS_RUNTIME` to its executable.

<a id="quickstart"></a>
## Read your first paper

1. Create a workspace and import a PDF with selectable text, a UTF-8 text file or Markdown.
2. Open the paper title and check a passage. Search the current page with Ctrl+F or the whole paper with Ctrl+Shift+F.
3. [Configure a model](docs/guides/getting-started.md#model), select the passage and ask which claims it supports. Click a cited page to check the answer.

<a id="documentation"></a>
## Documentation

[User guides](docs/README.md) · [CLI examples](docs/examples/README.md) · [HTTP API](docs/api/README.md) · [Architecture](docs/architecture/README.md) · [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md)

<a id="license"></a>
## License

[MITNC-1.0 · MIT + NO CLAUDE](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
