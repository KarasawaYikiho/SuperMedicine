# SuperMedicine

[English](README.md) · [安装指南](docs/guides/INSTALL.md) · [版本记录](CHANGELOG.md)

<!-- BEGIN GENERATED: release-metadata -->
源码版本 **Beta0.6.2** · [下载发布包](https://github.com/KarasawaYikiho/SuperMedicine/releases)
<!-- END GENERATED: release-metadata -->

<a id="product"></a>
## 研究工作区

SuperMedicine 按项目管理论文、笔记和分析工具。在[双栏阅读器](docs/guides/WEB.md#论文阅读器)里，一边读原文，一边选择段落提问，点击回答中的引用即可回到来源页。本地阅读和检索无需模型密钥。

| 选择版本 | 从哪里打开 |
| --- | --- |
| **Rust 原生版**　适合免安装使用、统计绘图和[实验记录归档](docs/guides/WEB.md#实验记录) | 双击解压目录中的 `SuperMedicineNative.exe`。 |
| **Python 兼容版**　适合沿用已有项目、OpenTUI、Python/R 工具和外部平台适配器 | 运行 `SuperMedicineInstaller.exe`，再打开安装目录中的 `SuperMedicineGUI.exe`。 |

两版分别保存数据。要把已有文献库[迁入原生版](docs/guides/INSTALL.md#native)，请先备份项目。迁入后两份数据各自独立，后续改动不会同步。

在[设置 → 外观](docs/guides/WEB.md#外观与操作)调整主题色、背景图和不透明度。终端界面按 Ctrl+T 调色。

<a id="safety"></a>
## 数据发送范围

提问前请核对模型和服务地址。模型会收到问题、相关文献片段和对话上下文。历史用量达到预算的 80% 时，自动压缩可能额外调用一次模型。用 `/context` 查看摘要或关闭自动压缩。本地模型和反向代理可在模型设置中填写 `BaseURL`。联网检索会把检索词发送给所选文献服务。

<a id="install"></a>
## 安装

**Windows**　从同一发布页下载应用 ZIP 和对应的 `.sha256` 文件。[核对校验值](docs/guides/INSTALL.md#verify)后完整解压，按上表选择入口。两个桌面程序都需要 Microsoft Edge WebView2。

**Python 源码版**　在 Python 3.10–3.13 虚拟环境中运行下列命令。

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m pip install -e .
supermedicine web
```

打开 <http://127.0.0.1:8000>。若从源码使用 OpenTUI，请安装 Node.js 26.4.0 及以上版本和 Bun 1.3.14 及以上版本。在仓库目录执行 `npm ci --ignore-scripts`，再运行 `supermedicine tui`。若 Bun 不在 PATH 中，请将 `SUPERMEDICINE_OPENTUI_JS_RUNTIME` 设为其可执行文件路径。

<a id="quickstart"></a>
## 阅读第一篇论文

1. 新建工作区，导入可选中文字的 PDF、UTF-8 文本或 Markdown 文件。
2. 点击论文标题查看正文。按 Ctrl+F 查找本页，按 Ctrl+Shift+F 查找全文。
3. [配置模型](docs/guides/WEB.md#第一次使用)，选中一段文字，点击「引用选文」，提问“这段文字支持哪些结论？”点击回答下方的页码核对原文。

<a id="documentation"></a>
## 文档

[中文操作指南](docs/guides/WEB.md) · [文档索引](docs/README.md) · [命令示例](docs/examples/README.md) · [HTTP API](docs/api/README.md) · [架构](docs/architecture/README.md) · [安全政策](SECURITY.md) · [参与贡献](CONTRIBUTING.md)

<a id="license"></a>
## 许可证

[MITNC-1.0 · MIT + NO CLAUDE](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES.md)
