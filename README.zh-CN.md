# SuperMedicine

[English](README.md) · [安装与卸载](docs/guides/INSTALL.md) · [桌面与 Web 指南](docs/guides/WEB.md) · [版本记录](CHANGELOG.md)

<!-- BEGIN GENERATED: release-metadata -->
当前版本：**0.5.0b0**
<!-- END GENERATED: release-metadata -->

发布系列：**Beta0.5.0**

<a id="product"></a>
## 从论文回到证据

每个研究项目都有独立的本地文献库。导入论文、检索正文、回看引用页，再决定是否采用回答。你还可以记录已复核的经验，运行统计工具，制作图表并整理参考文献。

| 入口 | 适合的任务 |
| --- | --- |
| Windows 桌面版 | 在同一窗口中导入论文、查看结果 |
| OpenTUI | 用键盘操作工作区和研究工具 |
| CLI 与 Web API | 重复执行命令，接入已有工具 |

Harness 运行检查和本地检索（RAG）是必需组件。四角色协作与断点恢复、OpenCode、Claude Code 按需启用。详见[功能清单](feature_manifest.json)。

<a id="safety"></a>
## 导入前请注意

本工具仅辅助科研，不提供临床建议。请对照原文复核结论、计算和引用。**本地检索不等于本地生成**：使用远程模型时，问题和文献片段可能会发往服务商。只使用获得授权的数据和服务，不要提交密钥或工作区。

<a id="install"></a>
## 安装

**Windows 压缩包：** 核对校验值，完整解压，运行 `SuperMedicineInstaller.exe`，选择独立目录。安装后打开**目标目录中**的 `SuperMedicineGUI.exe`。在该目录用 PowerShell 操作时，将下文的 `supermedicine` 换为 `.\dist\SuperMedicine.exe`。

**源码：** 建议在 Python 3.10–3.13 虚拟环境中执行：

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m pip install -e .
supermedicine status
```

浏览器界面运行 `supermedicine web`。从源码启动 OpenTUI 时，先安装 Bun，在项目目录运行 `npm ci`，再执行 `supermedicine tui`。若 Bun 不在 PATH 中，将 `SUPERMEDICINE_OPENTUI_JS_RUNTIME` 设为其可执行文件路径。[桌面依赖、更新与卸载](docs/guides/INSTALL.md)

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

[MIT](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES.md)
