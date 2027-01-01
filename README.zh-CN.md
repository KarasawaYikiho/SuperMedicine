# SuperMedicine

[English](README.md) · [安装与卸载](docs/guides/INSTALL.md) · [桌面与 Web 指南](docs/guides/WEB.md) · [版本记录](CHANGELOG.md)

<!-- BEGIN GENERATED: release-metadata -->
当前版本 **[v0.6.0](https://github.com/KarasawaYikiho/SuperMedicine/releases/tag/v0.6.0)**
<!-- END GENERATED: release-metadata -->

**Windows 原生版**　校验并完整解压 ZIP，双击 `SuperMedicineNative.exe` 打开研究工作台。Rust 原生版的桌面、浏览器、终端和命令行共用一个文献库，与 Python 兼容版分开存储。已有用户请先备份，再按[迁移指南](docs/guides/INSTALL.md#native)导入文献库。

<a id="product"></a>
## 研究工作区

每个项目都有独立的本地文献库。导入论文后，可以检索正文，打开引用页核对回答。工作区还支持保存笔记、分析数据、绘图和整理参考文献。

在论文库点击标题或「阅读」，打开[双栏阅读器](docs/guides/WEB.md#论文阅读器)。左侧翻阅原文，右侧就本文或选文向模型提问，点击引用可回到来源页。

在[实验记录](docs/guides/WEB.md#实验记录)中，可按类别和关键词查找流式细胞术、组织病理、单细胞组学、药物评价等肿瘤研究模板。桌面版和 Web 支持打开与导出 JSON，原生版还支持工作区归档和检索。

| 入口 | 适合的任务 |
| --- | --- |
| Windows 桌面版 | 在同一窗口中导入论文、查看结果 |
| OpenTUI | 用键盘操作工作区和研究工具 |
| CLI 与 Web API | 重复执行命令，接入已有工具 |

Harness 运行检查和本地检索（RAG）是必需组件。四角色协作与断点恢复、OpenCode、Claude Code 按需启用。详见[功能清单](feature_manifest.json)。

<a id="safety"></a>
## 数据发送范围

默认在本机检索文献。使用远程模型时，服务商会收到问题和匹配的文献片段。发送前请核对服务地址，确认有权分享这些资料。请勿将密钥或工作区提交到代码仓库。

<a id="install"></a>
## 安装

**Windows 兼容版** 核对校验值，完整解压，运行 `SuperMedicineInstaller.exe`，选择独立目录。安装后打开**目标目录中**的 `SuperMedicineGUI.exe`。在该目录用 PowerShell 操作时，将下文的 `supermedicine` 换为 `.\dist\SuperMedicine.exe`。

**源码：** 建议在 Python 3.10–3.13 虚拟环境中执行：

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m pip install -e .
supermedicine status
```

浏览器界面运行 `supermedicine web`。从源码启动 OpenTUI 时，先安装含 npm 的 Node.js 26.4.0 或更高版本，以及 Bun 1.3.14 或更高版本。在项目目录运行 `npm ci --ignore-scripts`，再执行 `supermedicine tui`。若 Bun 不在 PATH 中，将 `SUPERMEDICINE_OPENTUI_JS_RUNTIME` 设为其可执行文件路径。[桌面依赖、更新与卸载](docs/guides/INSTALL.md)

<a id="quickstart"></a>
## 不用密钥，先导入一篇论文

将 `paper.pdf` 换成一份可以选中文字的 PDF：

```sh
supermedicine workspace init --workspace demo
supermedicine paper import ./paper.pdf --workspace demo
supermedicine paper list --workspace demo
```

先查看索引状态，再[配置模型](docs/guides/WEB.md)，回到同一工作区提问。遇到问题可运行 `supermedicine diagnose`。

<a id="documentation"></a>
## 文档

[使用示例与索引](docs/README.md) · [架构](docs/architecture/ARCHITECTURE.md) · [安全政策](SECURITY.md) · [参与贡献](CONTRIBUTING.md)

<a id="license"></a>
## 许可证

[MITNC-1.0 · MIT + NO CLAUDE](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES.md)
