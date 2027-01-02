# SuperMedicine

[English](README.md) · [安装与迁移](docs/guides/INSTALL.md) · [版本记录](CHANGELOG.md)

<!-- BEGIN GENERATED: release-metadata -->
源码版本 **Beta0.6.22** · [下载发布包](https://github.com/KarasawaYikiho/SuperMedicine/releases)
<!-- END GENERATED: release-metadata -->

<a id="product"></a>
## 从论文追到证据

在一个工作区里收集论文、核对引用、整理笔记、分析数据和复核研究记录。阅读器把原文和对话并排放置，点击回答中的页码即可回到来源。检索结果可以保存为证据集，导出时会再次核对来源。

桌面、Web、终端和命令行共用一套 Rust 服务。网页界面由 Rust 编译为 WebAssembly。导入的 Python 和 R 工具按需启用。

在「分析工具」中为工作区添加统计、绘图和引用工具。打开「详情与设置」可更改计算权限或查看最近变更。[查看工具示例](docs/examples/README.md#使用内置工具)

<a id="install"></a>
## 打开工作台

| 场景 | 入口 |
| --- | --- |
| Windows 直接使用 | [核对并解压](docs/guides/INSTALL.md#verify)应用 ZIP，打开 `SuperMedicineGUI.exe`。桌面需要 Microsoft Edge WebView2。 |
| Windows 安装或更新 | 从解压目录打开 `SuperMedicineInstaller.exe`，选择安装目录。 |
| 浏览器 | 在终端运行 `supermedicine web`，打开 <http://127.0.0.1:8000>。 |
| 其他设备 | [配置 HTTPS](docs/guides/INSTALL.md#https)，在浏览器中输入访问密钥。持有该密钥的人共用所有工作区。 |
| 终端 | 运行 `supermedicine tui`，按 Ctrl+K 搜索功能。在论文库输入 `#1` [阅读原文](docs/examples/README.md#终端阅读论文)。Windows 问答用 Enter 换行，F4 发送。 |
| 从源码运行 | 安装 [rustup](https://rustup.rs/)，在仓库根目录运行 `cargo run --locked -- web`。 |

从旧版升级时，先备份项目，再按[迁移指南](docs/guides/INSTALL.md#native)导入文献、已确认的笔记和历史摘要。

<a id="quickstart"></a>
## 精读第一篇论文

1. 在「工作区」新建项目。在「论文库」导入 PDF、UTF-8 文本或 Markdown。
2. 打开论文。用「原版」查看 PDF 图表，用「文字」引用原文。按 Ctrl+F 搜本页，按 Ctrl+Shift+F 搜全文，按 Ctrl+D 收藏选文或当前页。无文字层的扫描页也能查看和标记。
3. 选中文字，点「记笔记」保存摘录和批注。在「研究笔记」点「原文」回到选中的段落。[终端阅读器](docs/examples/README.md#终端阅读论文)按 `N` 摘录，在笔记列表输入 `#编号` 回查。
4. 需要问答时，在「设置 → 模型服务」配置 Ollama、LM Studio 或其他服务。使用默认 Ollama 地址时，点击「选择已安装模型」即可填入名称。反向代理的 BaseURL 可保留端口和路径。
5. 选中文字，点击「引用选文」，询问“作者在这里给出了哪些依据？”逐条点开引用核对。

点击对话标题或输入 `/chats` 查找并切换对话。用 `/new` 讨论另一个问题，原来的草稿和阅读位置会保留在当前窗口。要在下次打开时查阅，点击对话旁的「··· → 保存到存档」。在[工作区存档](docs/guides/WEB.md#对话存档)里可选一个问题新建草稿。用 `/export` 导出全文和引用。

点击输入框旁的用量环或输入 `/context` 调整历史预算，`/compact` 立即压缩。主题色、背景图和透明度可在「设置 → 外观」调整。

<a id="safety"></a>
## 数据去向

本地阅读、检索和内置统计可离线进行。在线检索会发送检索词。提问时，所选模型会收到问题、相关片段和上下文。自动压缩可能额外请求一次已授权模型，失败时改用本地摘要。使用反向代理前请核对转发目标。

[换机时](docs/guides/INSTALL.md#backup)，先关闭应用并创建离线备份，单独保存校验摘要。恢复到新目录后，核对论文和笔记，重新填写模型密钥并授权本机目录。

<a id="documentation"></a>
## 深入使用

[操作指南](docs/guides/WEB.md) · [命令示例](docs/examples/README.md) · [统计与报告](docs/references/README.md) · [HTTP API](docs/api/README.md) · [宿主适配器](adapters/README.md) · [安全](SECURITY.md) · [文档索引](docs/README.md)

<a id="license"></a>
## 许可

[MITNC-1.0 · MIT + NO CLAUDE](LICENSE) · [第三方许可与署名](THIRD_PARTY_NOTICES.md)
