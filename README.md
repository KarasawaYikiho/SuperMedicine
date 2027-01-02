# SuperMedicine

[简体中文](README.zh-CN.md) · [Installation and migration](docs/guides/INSTALL.md) · [Changes](CHANGELOG.md)

<!-- BEGIN GENERATED: release-metadata -->
Source version **Beta0.6.22** · [Downloads](https://github.com/KarasawaYikiho/SuperMedicine/releases)
<!-- END GENERATED: release-metadata -->

<a id="product"></a>
## Follow a claim back to the paper

Organize papers, notes, analyses and research records by workspace. Read the original text beside the conversation, follow a citation back to its page and save useful passages as an evidence collection. SuperMedicine checks the sources again when you export a collection.

The desktop, browser, terminal and command line share Rust services. The browser client compiles from Rust to WebAssembly. You can import Python and R tools separately.

Add statistical, plotting and citation tools under **分析工具**. Open **详情与设置** to allow calculations, restrict a tool to previews, disable it or review recent changes in this workspace. [See tool examples](docs/examples/README.md#使用内置工具).

<a id="install"></a>
## Open the workbench

| Where | How |
| --- | --- |
| Windows, portable | [Verify and extract](docs/guides/INSTALL.md#verify) the application ZIP. Open `SuperMedicineGUI.exe`. The desktop uses Microsoft Edge WebView2. |
| Windows, installed | Open `SuperMedicineInstaller.exe` from the extracted folder and choose a destination. Use it again to update. |
| Browser | Run `supermedicine web` and visit <http://127.0.0.1:8000>. |
| Another device | [Configure HTTPS](docs/guides/INSTALL.md#https) and use the access key in each browser tab. Everyone with the key shares access to all workspaces. |
| Terminal | Run `supermedicine tui`. Press Ctrl+K to find a page. In the library, enter `#1` to [read the first paper](docs/examples/README.md#终端阅读论文). In Windows chat, Enter adds a line and F4 sends. |
| From source | Install [rustup](https://rustup.rs/) and run `cargo run --locked -- web` from the repository root. |

For an older project, back it up and [migrate its papers, confirmed notes and conversation summaries](docs/guides/INSTALL.md#native).

<a id="quickstart"></a>
## Read your first paper

1. Create a workspace under **工作区**. In **论文库**, import a PDF, a UTF-8 text file or Markdown.
2. Open a paper. Switch between **原版** for PDF figures and **文字** for quotes. Ctrl+F searches the page, Ctrl+Shift+F searches the paper and Ctrl+D bookmarks a selection or a page. Scans without a text layer support viewing and page bookmarks.
3. Select a passage and click **记笔记** to add a comment. Click **原文** in **研究笔记** to return to the passage. In the [terminal reader](docs/examples/README.md#终端阅读论文), press `N` to select lines. Enter the note’s `#` number to reopen the passage.
4. To ask questions, configure Ollama, LM Studio or another provider under **设置 → 模型服务**. For the default Ollama address, click **选择已安装模型** to pick an installed model. Keep the port and path prefix in the BaseURL of a reverse proxy.
5. Select a passage, choose **引用选文** and ask which evidence supports the claim. Follow the page links to check each citation.

Click the conversation title or enter `/chats` to search and switch conversations. Use `/new` to explore another question. The current window keeps your earlier draft and reading position. Choose **··· → 保存到存档** to revisit answers later. You can start a fresh draft from any question in a [workspace archive](docs/guides/WEB.md#对话存档). Use `/export` to download the full conversation and citations.

Click the ring beside the editor or enter `/context` to set a history budget. Use `/compact` to summarize earlier turns. Adjust the accent, background and opacity under **设置 → 外观**.

<a id="safety"></a>
## Where data goes

Local reading, retrieval and built-in statistics work offline. Online searches send the search terms to the selected service. Model requests include the question, relevant excerpts and context. Automatic compaction may make an additional request to the authorized model and falls back to a local summary on failure. Check the forwarding destination of any local proxy.

To [move your work](docs/guides/INSTALL.md#backup), close the app, create an offline backup and keep the receipt separately. Restore into a new directory, check your papers and notes, then enter model keys and approve local folders again.

<a id="documentation"></a>
## Learn more

[First workspace](docs/guides/getting-started.md) · [CLI examples](docs/examples/README.md) · [Statistics and reporting](docs/references/README.md) · [HTTP API](docs/api/README.md) · [Host adapters](adapters/README.md) · [Security](SECURITY.md) · [Documentation](docs/README.md)

<a id="license"></a>
## License

[MITNC-1.0 · MIT + NO CLAUDE](LICENSE) · [Third-party licenses and credits](THIRD_PARTY_NOTICES.md)
