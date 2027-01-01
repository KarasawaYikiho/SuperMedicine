# Windows 桌面版、Web 与 OpenTUI

[安装详情](INSTALL.md) · [文献入门](getting-started.md) · [常用命令](../examples/README.md)

## 使用 Rust 原生版

完整解压 Windows 发布包，双击 `SuperMedicineNative.exe`。首次迁移请先备份，并参阅[安装与旧文献库迁入](INSTALL.md#native)。在解压目录用 PowerShell 运行原生命令时，将下文的 `supermedicine` 替换成 `.\SuperMedicineNative.exe`。可选 `desktop`、`web` 和 `tui`，用 `-w` 指定工作区。

1. 新建或选择工作区，在论文库导入文件。用关键词查找证据，点击页码核对原文。扫描件和只有题录的记录可能无法检索。
2. 在设置中检查模型地址。远程问答会发送问题和检索片段，每次提交前请核对目标。Windows 原生版使用系统账户加密保存模型密钥。更换电脑或用户后，请重新输入或明确清除旧密钥。其他平台的本地数据库不额外加密，建议通过进程环境变量配置。
3. 在工具页启用需要的内置工具。检查示例参数，替换成自己的数据，先预检，再确认计算。统计与绘图页支持单独查看结果、质量检查和下载。请保留原始数据并复核统计假设。
4. 在候选列表逐条核对工作说明。确认后可下载文本，程序不会执行模板。原生终端按 Ctrl+K 搜索页面，Esc 取消，Ctrl+C 退出。要删除工作区，请在工作区页选中目标，按 Delete，再手动输入完整工作区 ID 确认。

运行 `supermedicine test` 可用临时样本检查导入、检索、统计和本地审计。自检不会打开你的文献库，也不调用模型。运行 `supermedicine diagnose` 可检查当前数据目录和配置。

### 论文阅读器

打开「论文库」，点击论文标题或「阅读」。左侧按页显示导入的原文文字，右侧可围绕这篇论文向模型提问。拖动中间的分隔线调整宽度。窄屏用「论文原文」和「论文问答」切换。

- 输入页码后按 Enter 跳页。按 Ctrl+F 查找本页文字，用 A− 和 A+ 调整字号。
- 选中原文后点击「引用选文」，输入问题，按 Enter 发送。Shift+Enter 换行。点击回答下方的页码可回到对应原文。
- 模型接收问题、本文片段和最多三轮相关对话。每篇论文的阅读进度、问答和草稿在当前窗口分别保留，刷新后清除。首次使用请在「设置 → 模型服务」配置模型。

只有题录的记录需另行导入正文。扫描件请先识别文字。

### 实验记录

在「实验」页选择工作区，按分类浏览模板，或搜索“流式”“IHC”“RNA-seq”等名称。填写标题、脱敏样本编号、原始文件位置与结果摘要，按需补充仪器和复核信息。文件位置按文本保存，原件需另行归档。

原生版点击「保存到工作区」，可在「已保存」中搜索、编辑或删除记录。若其他窗口已经更新了记录，先导出当前内容，再打开最新版本核对。原生版和兼容版都可用「导出 JSON」保存文件，用「打开 JSON」重新编辑。导入后保存会新建一条记录。

命令行用 `supermedicine experiment-record templates` 查看模板，用 `supermedicine experiment-record list -w demo --query 样本编号` 搜索。用 `experiment-record export ID -w demo` 导出 JSON，`experiment-record add -w demo` 从标准输入读取 UTF-8 JSON。

### 运行记录和删除范围

在原生版中，编辑或删除笔记时会检查你看到的版本。其他窗口已修改这条笔记时，请先重新打开并核对内容。使用命令行删除时，从 `experience show` 读取最新的 `revision`，并用 `experience delete ID --confirm ID --revision 版本号 -w 工作区` 确认。通用笔记还需加 `--general`，删除后所有工作区都将看不到它。

在对话历史里打开「运行与授权记录」，可查看当前工作区的尝试、耗时和拒绝次数。删除工作区会移除文献、私有笔记、实验记录、工具选择、问答摘要和候选模板。模型配置、通用笔记、全局日志和独立的运行审计记录仍保留。同名新工作区不会继承旧记录。备份和下载过的文件需要另外管理。

启用四角色复核后，程序仍会逐项检查权限。通过 `SM_CONFIG` 导入旧配置时，配套的策略可能禁止某些角色调用模型。此时程序会停止请求。请先核对策略与授权范围。

## 选择入口

| 使用方式 | 启动 | 退出 |
| --- | --- | --- |
| Windows 桌面版 | 完整解压 ZIP，打开 `SuperMedicineInstaller.exe`，选独立目录安装，再打开目标目录里的 `SuperMedicineGUI.exe` | 关闭窗口，受管的本机服务随之停止 |
| Python 桌面版 | 安装 `.[desktop]` 后运行 `supermedicine-gui` | 关闭窗口 |
| 本机浏览器 | 运行 `supermedicine web`，访问 <http://127.0.0.1:8000> | 在启动服务的终端按 Ctrl+C |
| OpenTUI | 源码版需 Node.js 26.4.0 及以上和 Bun 1.3.14 及以上。在项目目录运行 `npm ci --ignore-scripts` 和 `supermedicine tui` | 输入框外按 Q |

Windows 命令行可用安装目录下的 `.\dist\SuperMedicine.exe` 代替 `supermedicine`。若端口冲突，运行 `supermedicine web --port 8765`，再打开相应地址。

## 第一次使用

1. 在「工作区」创建项目，在「论文」导入一份能选中文字的 PDF。导入的是副本，原文件不变。
2. 查看索引结果。`ocr_required` 表示需要先识别文字；`imported_with_index_error` 表示已保存副本但索引失败。修正原因后可重新导入。
3. 在「设置」的 LLM 区域填写服务商、接口格式、地址、模型和密钥环境变量名，再切换到该模型。环境变量须在启动前设置；直接输入密钥会把它写入本地配置。
4. 在「对话」选择同一工作区，输入“仅依据当前工作区证据，概括研究对象，列出文献标题与页码”。打开对应页面复核。若提示证据不足，先查选中的工作区与索引，再调整问题。

同名服务商、同一地址可只修改部分参数；换地址要重新填写模型和密钥来源。超时必须大于 0，生成长度为正整数。温度范围 0–2（Anthropic 为 0–1），Top P 范围为 (0, 1]。中断或超长的回答不能当作完整结果。

## 预览分析命令

在「工具」中扫描 Python 或 R 工具，导入工作区后点「检查」。输入工作区相对路径，指定分析方法与列名，或填写 UMAP 维数、邻居数和随机种子。留空输入时，内置脚本使用示例数据。**检查不会运行脚本**，也不能证明数据列、行数或依赖满足要求。需要实际计算时，先审阅脚本，再按工具目录里的 README 操作。

## 终端快捷操作

按 Ctrl+K 搜索命令，用方向键或 Tab 选择，Enter 确认。输入框外按 M 打开菜单，按 ? 查看帮助，按 F 最大化或还原页面。用 PgUp / PgDn 滚动。输入框内不要粘贴密钥。

Esc 会先关闭已打开的菜单或浮层。生成回答时再按 Esc 可取消请求，问题会保留，便于修改后重试。切换工作区后，先核对当前工作区名称再提交问题。需要跨工作区使用的经验，请明确选择通用范围并确认保存。

| 页面 | 输入 |
| --- | --- |
| 模型 | 已有名称可切换；新增示例：`add:demo https://api.example.com/v1 model DEMO_API_KEY timeout=60 max_tokens=2048`，先替换示例值 |
| 论文 | `search:关键词` 或 `search:crossref:关键词`，选中候选项再导入 |
| 工具 | `python` 或 `r` 扫描；`add:python/heatmap` 导入；`check:python/heatmap` 只检查 |
| 权限 | `multi:on` 或 `multi:off` 切换四角色工作流 |

在已导入工具的工作区，可在工具 ID 后加一个 JSON 对象，例如 `check:python/python-data-analysis {"tool_kind":"kmeans","columns":"x1,x2","clusters":3}`。路径用 `input_path` 和 `output_path`，UMAP 参数用 `n_neighbors`、`n_components` 和 `seed`。KMeans 默认分两组，Web 的「聚类数」和 CLI 的 `--clusters` 均可设为 2–256，且不能超过不同完整观测的数量。

## 数据、更新与移除

- 工作区位于 `workspaces/<id>`。`SM_PROJECT_ROOT` 指定项目根目录；`SM_CONFIG` 指向配置文件，配置相关状态跟随该文件。换设备前备份工作区、`.supermedicine` 及外置配置目录。
- 关闭程序，用新版安装器选择原安装目录即可更新。默认目录为 `%LOCALAPPDATA%\SuperMedicine`。不要选解压目录。
- 无 Python 时，从原解压目录运行 `.\SuperMedicineInstaller.exe --uninstall-dir "D:\你的安装目录"` 并确认。普通卸载保留工作区和配置。源码安装可先运行 `python uninstall_entry.py --dry-run` 预览。

## 连接与诊断

在「诊断」检查配置、模型和安装；命令行可用 `supermedicine diagnose` 和 `supermedicine log location`。连接中断时先确认服务仍在运行，重连后再提交未完成的问题。

默认使用本机回环地址。非回环监听必须提供 `--auth-token-file`，不要在 URL 中传递令牌。浏览器把访问令牌保存在当前标签页的 `sessionStorage`。远程访问还需 HTTPS 和访问控制；不要在远程监听时使用开发重载。远程模型可能收到文献片段，导入前确认数据授权。
