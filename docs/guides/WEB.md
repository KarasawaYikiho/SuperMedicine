# SuperMedicine 中文操作指南

[下载安装](INSTALL.md) · [论文阅读器](#论文阅读器) · [实验记录](#实验记录) · [故障排查](#连接与诊断)

## 选择入口

Windows 用户先[校验并完整解压发布包](INSTALL.md#verify)。桌面版需要 Microsoft Edge WebView2。原生版和兼容版各自保存数据，换版本前请[备份并迁入文献](INSTALL.md#native)。

| 入口 | Rust 原生版 | Python 兼容版 |
| --- | --- | --- |
| 桌面 | 打开解压目录中的 `SuperMedicineNative.exe` | 运行 `SuperMedicineInstaller.exe`，选择独立目录安装，再打开安装目录里的 `SuperMedicineGUI.exe` |
| 浏览器 | `.\SuperMedicineNative.exe web` | `supermedicine web` |
| 终端 | `.\SuperMedicineNative.exe tui`，使用 Ratatui | `supermedicine tui`，使用 [OpenTUI](INSTALL.md#opentui) |

在 PowerShell 中运行原生命令时，先进入解压目录。兼容版安装包用户可在安装目录用 `.\dist\SuperMedicine.exe` 代替 `supermedicine`。Python 源码安装了 `.[desktop]` 后也可运行 `supermedicine-gui`。

浏览器访问 <http://127.0.0.1:8000>。端口占用时，在 `web` 后加 `--port 8765`，再打开 <http://127.0.0.1:8765>。关闭桌面窗口会停止它启动的服务。手动启动的服务请在对应终端按 Ctrl+C 停止。

## 第一次使用

1. 在「工作区」新建项目，记下工作区 ID。进入「论文库」，选中该工作区，点「导入论文」。
2. 选择一份能复制文字的 PDF、UTF-8 文本或 Markdown。原生版用文件选择器上传，单个文件上限 64 MiB。兼容版填写**运行服务的电脑上的文件路径**。导入时会保存副本，源文件保持原样。
3. 打开标题，核对一页文字。原生版也可在「检索正文」中找关键词。「互联网检索」会把检索词发给所选的 PubMed 或 Crossref，只有题录的记录还需导入正文。
4. 需要问答时，打开「设置 → 模型服务」，核对接口格式、服务地址和模型，保存并选中。Windows 原生版用当前用户的系统凭据加密密钥。兼容版可填环境变量名，变量应在启动前设置，直接填写密钥会写入本地配置。
5. 要比较多篇文献，进入「证据问答」，选中同一工作区，输入“请根据本工作区的证据概括研究对象，并列出标题与页码”。点击来源逐项核对。要精读单篇，使用下方的阅读器。

| 导入状态 | 处理方式 |
| --- | --- |
| `imported` | 抽查需要引用的页面，确认文字完整。 |
| `ocr_required` | 对扫描件做文字识别，再导入能选中文字的版本。 |
| `not_indexed` | 已归档。要检索正文，请补充带文字的文件。 |
| `imported_with_index_error` | 已保存副本。查看提示，检查文件和可用空间后重新导入。 |

### 论文阅读器

在「论文库」点击标题或「阅读」。左侧按页显示提取的原文文字，图表和排版请查看原始 PDF。右侧是当前论文的问答。拖动中间的分隔线可调整宽度，双击可还原。窄屏下用「论文原文」和「论文问答」切换。

| 操作 | 方法 |
| --- | --- |
| 定位原文 | 输入页码后按 Enter。按 Ctrl+F 在本页查找，用 A− 和 A+ 调整字号。 |
| 引用段落 | 选中本页不超过 4,000 字的原文，点「引用选文」，再输入问题。 |
| 发送问题 | 每次最多 2,000 字。Enter 发送，Shift+Enter 换行。发送前核对模型地址和共享范围。 |
| 核对答案 | 点击回答中的页码，回到所引页面核对上下文。取消或中断后，可修改问题再提交。 |

远程模型会收到问题、本文相关片段及最多三轮近期对话。阅读进度、问答和草稿按论文保存在当前窗口，从论文库重新打开可继续。刷新页面或关闭窗口前，请先保存需要保留的内容。「清空对话」清除当前窗口中这篇论文的问答。

### 实验记录

进入「实验」，按分类浏览模板，或搜索“流式”“IHC”“RNA-seq”等名称。填写标题、脱敏样本编号、仪器、原始文件位置、结果摘要和复核信息。文件位置按文本保存，请单独归档原始文件。

- **原生版**可选择工作区并点「保存到工作区」。在「已保存」中搜索、编辑或删除记录。若另一窗口已更新记录，先导出当前内容，再打开最新版本核对。
- **两版**都可用「导出 JSON」保存文件，用「打开 JSON」恢复编辑。打开文件后再保存到工作区会新建记录。

原生版命令行可列出模板、搜索记录并导出 JSON。把 `demo` 和 `ID` 换成实际的工作区与记录 ID。

```powershell
.\SuperMedicineNative.exe experiment-record templates
.\SuperMedicineNative.exe experiment-record list -w demo --query 样本编号
.\SuperMedicineNative.exe experiment-record export ID -w demo
```

## 预览分析命令

在「分析工具」选中工作区。两版的检查结果用途不同。

- **原生版**先启用内置工具，用自己的数据替换示例参数，预检通过后再确认计算。统计与绘图页可查看结果、质量检查并下载文件。请对照原始数据核实分析条件。
- **兼容版**先扫描 Python 或 R 工具，添加到工作区后点「检查」。填写工作区相对路径、分析方法和列名，核对生成的命令。检查只预览参数。要运行脚本，请先审阅工具目录的说明、依赖和输入文件。

[本地示例](../examples/README.md)分别演示原生版的描述统计和兼容版的命令预览。

## 使用 Rust 原生版

在解压目录运行 `.\SuperMedicineNative.exe status` 查看当前版本、工作区数量和模型状态。用 `-w` 指定工作区，例如 `.\SuperMedicineNative.exe history --runs -w demo`。在候选列表中可逐项核对工作说明，确认后下载静态模板。

### 运行记录和删除范围

在「对话历史」打开「运行与授权记录」，查看当前工作区的尝试次数、耗时和拒绝记录。启用四角色复核后，每个角色都要通过权限检查。若请求被拒绝，检查当前策略及 `SM_CONFIG` 指定的配置。

「研究笔记」中的通用笔记对所有工作区可见。编辑或删除时如遇版本冲突，请重新打开最新内容。命令行先用 `experience show ID -w demo` 取得 `revision`，再用 `experience delete ID --confirm ID --revision 版本号 -w demo` 确认。删除通用笔记还需加 `--general`。

删除工作区会移除文献副本、私有笔记、实验记录、工具选择、问答摘要和候选模板。模型配置、通用笔记、全局日志及独立审计记录仍保留。同名新工作区使用新的实例 ID。请单独管理备份和已下载的文件。

## 终端快捷操作

**原生版**按 Ctrl+K 搜索页面，Tab 切换导航和输入框，Enter 提交，Esc 取消或返回，Ctrl+F 展开正文，Ctrl+C 退出。工作区页输入 `+demo 阅读项目` 可新建工作区。在导航状态按 Delete，需要手动输入完整工作区 ID 才会删除。向远程模型提问前，核对目标后输入 `YES` 授权本次发送。

**OpenTUI** 按 Ctrl+K 搜索命令，用方向键或 Tab 选择，Enter 确认。离开输入框后，按 M 打开菜单，按 ? 查看帮助，按 F 切换最大化，按 Q 退出。PgUp 和 PgDn 滚动。Esc 先关闭浮层，生成中可取消请求并保留问题。

| OpenTUI 页面 | 输入示例 |
| --- | --- |
| 模型 | 输入已有名称切换。新增可用 `add:demo https://api.example.com/v1 model DEMO_API_KEY timeout=60 max_tokens=2048`，请替换地址、模型和密钥环境变量名。 |
| 论文 | 用 `search:关键词` 或 `search:crossref:关键词` 联网查找，选中候选项后导入。 |
| 工具 | 用 `python` 或 `r` 扫描，`add:python/heatmap` 添加，`check:python/heatmap` 预览命令。 |
| 权限 | `multi:on` 与 `multi:off` 分别开启和关闭四角色工作流。 |

对已添加的工具，可在 ID 后附 JSON 参数。例如 `check:python/python-data-analysis {"tool_kind":"kmeans","columns":"x1,x2","clusters":3}`。用 `input_path`、`output_path` 指定路径。KMeans 默认分两组，聚类数范围为 2–256，且不能超过不同完整观测的数量。

## 数据、更新与移除

更新前先关闭程序，备份后再换版本。两版的常规卸载都会保留工作区和配置。

| 版本 | 备份内容 | 维护 |
| --- | --- | --- |
| Rust | 用 `.\SuperMedicineNative.exe diagnose` 查找数据目录，完整复制该目录。换电脑或系统账户后重新输入密钥。 | [迁入文献、安装与卸载](INSTALL.md#native) |
| Python | 备份项目根目录下的 `workspaces`、`.supermedicine` 以及 `SM_CONFIG` 指向的外部配置目录。可用 `SM_PROJECT_ROOT` 指定项目根目录。 | [更新与卸载](INSTALL.md#update-or-remove) |

## 连接与诊断

- **工作区为空**　核对版本、数据目录和工作区 ID。命令行需显式指定工作区。
- **回答中断**　确认服务仍在运行。重新连接，检查模型和来源后再提交问题。
- **本机诊断**　原生版用 `.\SuperMedicineNative.exe diagnose` 检查配置，`.\SuperMedicineNative.exe test` 用临时数据自检。兼容版用 `supermedicine diagnose` 和 `supermedicine log location` 查找问题。分享日志前删去个人信息与密钥。
- **网络访问**　原生版在本机提供服务。兼容版监听非回环地址时必须设置 `--auth-token-file`，并配置 HTTPS 和访问控制。浏览器将访问令牌保存在当前标签页的 `sessionStorage`。请勿把令牌写入 URL。
