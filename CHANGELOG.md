# Changelog

Source version **Beta0.7.0**.

## [Beta0.7.0]

桌面、网页、终端和命令行现在共用 Rust 工作台。Windows 用户解压后打开 `SuperMedicineGUI.exe` 即可使用。网页由 Rust 编译为 WebAssembly。只有导入相应工具时才需要 Python 或 R。

### 论文与对话

- 在原版 PDF 和可选中文字之间切换，全文查找、保存书签，或把选文连同批注存为笔记。从笔记可回到原页和原句。
- 对话支持置顶、分支、存档和 Markdown 导出。搜索论文对话时也能找到尚未发送的选文，列表会标明页码。书签写入成功后若列表刷新失败，界面会提示重新打开列表。
- 点击用量环查看对话预算和摘要，输入 `/compact` 可立即压缩。自动摘要失败时改用本地提取。公式在本机排版，可复制 LaTeX 原文。
- 支持带路径前缀的本机反向代理、OpenAI 兼容服务和 Ollama 原生接口。原生接口会检查普通回复及每段流式回复的来源标记。

### 研究与数据

- 终端阅读时按 `N` 摘录。实验记录可关联论文，按修订版送审、归档和导出。统计与绘图保留大整数及缺失观测的位置。
- 支持 HTTPS 跨设备访问、离线备份和恢复。恢复后请重新填写模型密钥并授权本机目录。

**升级前请关闭旧版。** 已使用原生版的用户先[备份资料](docs/guides/INSTALL.md#backup)，再从新解压目录启动或更新安装。旧 Python 版用户请保留原目录，另选空目录安装，按[迁移指南](docs/guides/INSTALL.md#native)导入资料。

[核对下载文件](docs/guides/INSTALL.md#verify) · [论文阅读器](docs/guides/WEB.md#论文阅读器) · [对话与上下文](docs/guides/WEB.md#对话与上下文) · [终端快捷键](docs/examples/README.md#在终端工作台操作)

## [Beta0.6.22]

- 在终端阅读论文时按 `N`，用方向键选行、扩选并添加批注。保存后可从笔记回到同一处原文。
- 论文列表后台刷新时，内容未变的行会保留键盘焦点，点击标题也能正常打开原文。
- 小屏窗口把通知放在标题栏。点击可查看全文，也能用键盘展开和关闭，输入框与发送按钮保持可用。
- 修正 Welch 检验在两组均值非常接近或相差极大时的概率，以及大基数数据的四分位距异常值计数。
- 统计报告和图表规格保留可精确表示的大整数。导入时检查重复字段，绘图时提示缺失观测并保留缺口。
- 修复共用构建目录时网页资源可能来自另一份源码的问题。终端日志按行显示，管道输出兼容原格式。

从旧版升级时，请先[备份资料](docs/guides/INSTALL.md#backup)。桌面、Web、终端和命令行已统一为 Rust 实现，网页使用 WebAssembly。Python 和 R 仅用于按需导入的工具。原有资料的导入步骤见[迁移指南](docs/guides/INSTALL.md#native)。

[终端阅读](docs/examples/README.md#终端阅读论文) · [对话与上下文](docs/guides/WEB.md#对话与上下文) · [统计与绘图](docs/guides/WEB.md#统计与绘图)

## [Beta0.6.21]

- 在终端「研究笔记」输入摘录旁的 `#编号` 即可打开原文。命令行可用 `experience list --linked` 筛选摘录，再用 `experience source` 核对位置。
- 桌面和网页从笔记打开原文时，一次读取即可核对笔记、论文与页内位置。修复部分屏幕上提示遮住发送或停止按钮的问题。
- 保存成功后可立即查看最新笔记。删除后的条目即刻移除，即使随后刷新列表失败也不会重新出现。
- 重新生成回答时，未发送的草稿和选文保留原分支。发送期间锁定本次协作和恢复选项。
- 修复原生程序解析相邻小数时丢失精度的问题。升级后请重新预检含小数的 Python 或 R 工具参数。

[终端阅读](docs/examples/README.md#终端阅读论文) · [对话与上下文](docs/guides/WEB.md#对话与上下文)

## [Beta0.6.20]

- 在论文阅读器中选中文字或打开书签，即可记笔记。保存后点「原文」可回到同一页、同一段落。
- 笔记出现编辑冲突时可转为新草稿。修复保存期间继续编辑、撤销改动或刷新列表失败时的状态错误。
- 统计与绘图按工作区保留数据、列选择、尺寸和结果。修复快速修改标题后预览消失，以及导出时相邻数值变成同一个数的问题。
- 终端调回的历史问题经编辑后仍按提问处理。已删除工作区的草稿和会话会在刷新时释放。

[研究笔记](docs/guides/WEB.md#研究笔记) · [统计与绘图](docs/guides/WEB.md#统计与绘图)

## [Beta0.6.19]

- 分析工具按工作区保留未完成的参数和表格。格式有误或质量检查未通过时，可继续编辑。恢复草稿会先核对工具修订号。
- 在终端存档中按 Ctrl+R 选择一轮问题，可新建未发送的对话，原草稿和编辑位置保留。
- 复核模板保存后，较晚到达的回执会保留新改动。列表刷新失败时，会明确提示哪项操作已完成。
- 旧库检查兼容早期四表结构，区分没有用户表、用户表为空和未完成检查。

[分析工具](docs/guides/WEB.md#分析工具) · [终端快捷键](docs/examples/README.md#在终端工作台操作) · [检查旧版资料库](docs/guides/INSTALL.md#检查旧版资料库)

## [Beta0.6.18]

- 论文库按工作区保留已选文件、标题、检索词和在线来源。取消导入前可确认是否放弃已填内容。
- 修复中文输入法选词时误触联网检索和页面跳转。阅读器确认选词后立即高亮，Esc 逐层关闭面板和阅读器。
- 窄屏菜单打开时，查找快捷键不再操作背景对话。存档中的问题若与快捷命令同名，会提示先复制并补充提问。
- 命令行、适配器、桌面和安装程序补全中文帮助，支持在各级命令查看参数、默认值和可选值。

[论文阅读器](docs/guides/WEB.md#论文阅读器) · [命令行示例](docs/examples/README.md)

## [Beta0.6.17]

- 可从工作区存档复制一个问题，或用它在当前工作区、当前论文中新建草稿。确认后可先编辑再发送，原对话和已有草稿保留。
- `diagnose config --key rag-top-k` 可单独核对一项配置的来源和未生效原因。检索与任务限制还会显示生效数值。
- 跨设备查看和导出对话时，统一标明存档属于工作区。

[复用存档问题](docs/guides/WEB.md#对话存档) · [核对配置来源](docs/examples/README.md#核对配置来源)

## [Beta0.6.16]

- Windows 终端问答用 Enter 换行，F4 发送。粘贴多行文本不会直接执行命令、切换模型或删除工作区。修复组合字符和表情在输入时缺失的问题。
- 切换模型前可核对名称、地址和本机或远程类型。确认期间若配置已变更，终端会要求重新选择。
- 网页拒绝多行密钥。无法加密保存时，设置页会说明如何启用密钥保护，仍可配置无密钥的本机模型。
- 跨设备阅读时隐藏不可用的管理入口。登录失效后及时释放问答输入框，保留草稿。分析工具在当前工作台打开统计页，独立统计页离开前会检查未保存的输入。

[终端快捷键](docs/examples/README.md#在终端工作台操作) · [工作台使用指南](docs/guides/WEB.md)

## [Beta0.6.15]

- 新增离线检查、备份、校验和恢复命令。换机时可核对两库记录数量，保留原文和证据定位。恢复到新目录后可先检查再切换。
- 离线备份移除已保存的模型密钥和本机目录授权。Linux 和 macOS 可用独立密钥文件加密保存模型密钥。Windows 继续使用当前用户的 DPAPI。
- 可用 `init --import-llm-env` 明确保存并选中环境中的模型服务。普通启动仍临时使用这份配置。
- 模型设置和系统诊断显示密钥保护方式。命令行拒绝空白、多行或超长密钥，保留原配置。

[备份与恢复](docs/guides/INSTALL.md#backup) · [保存模型密钥](docs/guides/INSTALL.md#model-keys)

## [Beta0.6.14]

- Web 工作台支持通过 HTTPS 在另一台设备上使用。默认仍在本机运行。跨设备访问须指定监听 IP、证书、私钥和访问密钥文件。
- 登录状态只保留在当前标签页。登录失效时保留草稿，重新登录后可核对并手动提交。退出前会提醒保存未完成的内容。
- 受保护的工作台可阅读和导出论文、对话及分析数据。模型配置、路径权限、日志、诊断与关闭服务由本机管理。
- 修复终端从帮助或主题页返回时丢失阅读与检索位置的问题。Ctrl+R 只调回匹配当前筛选的问题，长文分页保留完整字符。
- 在其他窗口删除对话存档后，终端翻页会停止显示旧内容并提示刷新。

[跨设备访问](docs/guides/INSTALL.md#https) · [API 认证](docs/api/README.md#authentication)

## [Beta0.6.13]

- 终端可按列表编号打开论文，或从检索结果跳到原文。翻页、调整窗口宽度或查看书签后，按 Esc 返回原位置。
- 终端整页书签和桌面、网页共用。打开旧检索结果前会核对论文版本和页面内容。
- 修复同一份原件改名后再次导入导致证据集无法查看或导出的问题。已失效的旧记录需要重新检索并保存。
- 调整窗口宽度时，阅读器、侧栏和统计页面会将键盘焦点留在可用控件上。按 Esc 先关闭当前菜单。

[终端阅读](docs/examples/README.md#终端阅读论文) · [阅读器操作](docs/guides/WEB.md#论文阅读器)

## [Beta0.6.12]

- 在「分析工具 → 详情与设置」为每个工作区选择启用、仅预检或停用。终端和命令行共享设置与变更历史。
- Python 和 R 工具支持停用、重新启用和原子替换。更改版本或状态后，需要重新预检。工具变更时，网页会保留本次输入供核对。
- 修复切换工作区后笔记列表加载导致保存按钮移位的问题。

[内置工具](docs/examples/README.md#使用内置工具) · [更新外部工具](external-tools/README.md#更新和移除)

## [Beta0.6.11]

- 终端支持保存最近八轮问答、检索工作区存档并翻页阅读。存档确认会显示实际保存范围。
- 修复极小量级样本的标准差、组间比较和回归计算。Kaplan–Meier 风险表保留只有删失、没有事件的时点。
- 统计和绘图在读取 JSON、CSV 或 TSV 时检查数值精度。超出表示范围的数值会提示核对，文本标签保留原样。

[终端问答](docs/examples/README.md#在终端工作台操作) · [统计与绘图](docs/guides/WEB.md#统计与绘图)

## [Beta0.6.10]

- 「系统诊断」新增可展开的配置来源，解释数据目录、模型服务、密钥、检索和任务限制如何生效。终端按 F2 查看，命令行可用 `diagnose config`。
- 新增五个环境选项，可临时收紧检索和任务限制。诊断会指出未采用的选项及原因。
- 用 `workspace inspect-legacy-db` 检查旧版资料库，在确认后可将原始文件备份到新位置。检查和备份都保留原文件。

[配置来源](docs/examples/README.md#核对配置来源) · [旧库检查](docs/guides/INSTALL.md#检查旧版资料库)

## [Beta0.6.9]

- 证据问答和论文阅读器可将已完成的问答保存到工作区。重新打开后，可按标题或正文搜索，查看分支、星标、来源并下载 Markdown。
- 命令行新增 `archive`，可查找、查看、导出和删除同一份存档。写入文件时保留已有文件，删除时需确认存档 ID。
- 修复回答结束时处理步骤收起导致下方按钮移位、点击失效的问题。

[对话存档](docs/guides/WEB.md#对话存档) · [命令示例](docs/examples/README.md#读取对话存档)

## [Beta0.6.8]

- 论文阅读器可切换 PDF 原版面和文字。图表和扫描页支持缩放、适应宽度和整页书签。查找、选文和引用跳转自动显示对应的文字。
- 翻页或关闭阅读器会取消未完成的预览。页面请求会核对论文的导入版本，避免删除重导后混用两个版本。

[论文阅读器](docs/guides/WEB.md#论文阅读器) · [本地接口](docs/api/README.md)

## [Beta0.6.7]

### 对话

- 证据问答和论文阅读器可在本机排版数学公式。单独复制公式时保留 LaTeX 标记，导出的 Markdown 也保留原文。
- 网页、桌面和终端在模型开始返回数据时显示「接收模型响应」。Ollama 交互对话使用原生流式接口。证据复核完成后显示正文。
- 修复代理分段返回时可能混入中间消息、重复统计用量或丢失缓存用量的问题。连接中断时保留草稿，等待手动重试。

### 验证

- 同一 CI 任务内的测试和静态检查可复用 WebAssembly 编译结果。Python 和 R 绘图工具分别准备独立环境，并行安装依赖。

[对话与上下文](docs/guides/WEB.md#对话与上下文) · [流式响应](docs/api/README.md#流式问答)

## [Beta0.6.6]

### 本机模型

- 网页和桌面可从 Ollama 的已安装列表选模型，查看模型大小。首次配置使用默认本机地址，已保存的服务沿用各自的端口与反向代理路径。
- 命令行运行 `supermedicine llm models` 查看默认服务的模型。在终端工作台的模型名称输入框按 F3 打开列表，按 Esc 回到原草稿。
- 只有主动打开列表才会请求服务。读取列表不会切换模型，配置在其他窗口被修改后需重新核对。

### 对话与阅读

- 编辑旧问题时，用量环显示该轮之前的上下文。退出编辑后可手动压缩当前分支。
- 未选择工作区时提示先选择项目。阅读器的快捷提问替换草稿前会请求确认。
- 删除论文再导入同一文件时，旧页面的首轮重试会被拦截。长对话的清空与删除一次撤销所有仍有效的分支。

[配置本机服务](docs/guides/WEB.md) · [命令和快捷键](docs/examples/README.md)

## [Beta0.6.5]

### 多个对话

- 在证据问答或论文阅读器中点击标题，按名称、草稿、选文或问答查找对话。可以置顶、改名和单独删除。新建对话时保留旧对话的草稿和阅读位置。
- 选中较早的回答后，输入框会显示从哪一轮继续，也可回到最新一轮。上下文失效时可把草稿转入新对话，核对后再发送。
- 终端按 F3 查看对话，Ctrl+N 新建，Alt+← 或 Alt+→ 切换。清空或删除前需要手动确认。
- 修复缩小预算后摘要占满上下文、重新导入论文后旧记录仍可参与问答，以及键盘焦点被菜单遮挡的问题。

### 模型与本机设置

- 新增 Ollama 本机原生接口，保留 OpenAI 兼容预设。可填写回环地址、端口和代理路径。切换协议前会清空临时输入的密钥。
- 支持解析代理返回的 SSE 或 NDJSON。完整回答通过证据复核后分段显示，保留服务报告的用量。
- 多个窗口同时修改模型配置时会提示版本冲突。遇到损坏的模型配置或背景图片时，仍可使用其他正常设置。
- 减少多页 PDF 导入时的重复解析。交互式终端会处理不可见控制字符，管道和文件保留原始输出。

[对话和模型](docs/guides/WEB.md) · [终端操作](docs/examples/README.md#在终端工作台操作)

## [Beta0.6.4]

### 论文与对话

- 阅读器支持整页书签与选文书签。按 Ctrl+D 保存当前位置，重新打开后从书签回到原页和原句。
- 小屏横向阅读时，查找和书签可交替展开，保留查找词。用键盘移除书签后，焦点移到相邻条目。
- 编辑旧问题时，清空输入框或发送失败都会保留原来的对话分支。点击「取消编辑」可保留草稿并回到当前对话。
- 导入论文时可点「停止导入」，保留所选文件以便重试。改进 PDF 页序、字体和图中文字检查，扫描件的 OCR 文字层仍可检索。

### 导航与工具

- 修复快速导航按回车打开错误选项、窄屏菜单焦点移到遮罩背后和上下文面板关闭按钮被挡住的问题。
- Python 和 R 绘图工具会区分缺少依赖和依赖无法加载，并列出需要检查的包名。
- 修正单因素方差分析中极小的 p 值被算作零、Kaplan–Meier 曲线在 50% 附近误判中位生存时间，以及数值跨度较大时四分位数失真的问题。

[阅读器与问答](docs/guides/WEB.md) · [外部工具](external-tools/README.md)

## [Beta0.6.3]

### 统一工作台

- 桌面、浏览器、终端和命令行使用同一套 Rust 服务。浏览器界面编译为 WebAssembly，终端使用 Ratatui。内置统计和绘图随程序运行。
- Windows 便携用户可直接打开 `SuperMedicineGUI.exe`。安装器可同时更新命令行和桌面入口，卸载时保留个人文件。旧项目可迁入论文、已确认的笔记与历史摘要。
- Python 和 R 独立为七个可导入工具。按工作区保存已审阅的脚本副本，先预检再确认执行。

### 阅读与记录

- 选中检索结果可保存为证据集。打开和导出时重新核对来源，点击段落可回到文献原页。
- 实验记录可保存为命名表单，关联文献并按修订版送审、退回、归档和导出。
- 修复笔记保存过程中切换工作区可能遗留旧修订的问题。新增未保存提示和目录授权的一次性确认码。
- 可展开检索详情查看匹配范围，按修订号导出单篇笔记，或批量下载 JSON 和 Markdown。

### 工具与诊断

- 工具清单支持按语言筛选、本机目录扫描和终端确认导入。终端新增提供商编辑、密钥遮罩和可跳过的回答动效。
- 图表可从数据表或已保存的规格重绘，支持面板编号和文件检查。质量检查未通过时停止导出。
- 日志可按会话、来源、级别和事件筛选，支持跟随与旧日志导入。任务检查区分记录完整性和执行结果。
- 安装诊断区分便携与登记安装，检查内嵌资源、程序文件和卸载条件。

[安装与迁移](docs/guides/INSTALL.md) · [操作指南](docs/guides/WEB.md) · [命令示例](docs/examples/README.md)

## [Beta0.6.2]

### 精读与查找

- 阅读器按 Ctrl+F 查找本页，点「全文」或按 Ctrl+Shift+F 搜索整篇论文。Enter 和 Shift+Enter 可跨页跳转，空白页保留原页码。查找在本机完成。
- 在当前窗口重新打开论文可回到上次阅读位置。切换文献会取消旧查找，页面加载失败时保留上一次成功阅读的进度。
- 更新 Windows 原生版的编译依赖和错误处理组件，核对第三方许可。

Windows CI 验证包为 `SuperMedicine.Beta0.6.2.zip`。公开下载仍以 [Releases](https://github.com/KarasawaYikiho/SuperMedicine/releases) 中的最新版本为准。

## [Beta0.6.1]

### 对话与论文阅读

- 输入框旁的用量环显示对话历史占用。默认预算为 4,096 个 Token。达到 80% 时，已授权的模型会概括较早的问答。摘要调用可能额外计费，调用失败时自动改用本地摘要。
- 点击回答下方的「更多」可收藏、编辑问题或从本轮继续。使用 `/find` 查找内容，`/export` 导出完整对话和引用。每个工作区和每篇论文分别保留上下文。
- 问答实时显示处理进度。原生版和论文阅读器在复核通过后分段显示正文。回答有明确结论时，分析段落自动收起，可随时展开。支持显示内嵌图片。
- 在「设置 → 模型服务」中选择 Ollama、LM Studio 或本机反向代理，核对 BaseURL 和模型名称后即可使用。

### 界面与终端

- 在「设置 → 外观」中调整主题色、背景图片和不透明度。亚克力面板、动效及自动折叠可分别开关。
- 终端按 Ctrl+T 调整主题，按 F2 查看处理步骤。命令行默认精简状态信息，使用 `status --verbose` 查看详情。日志统一标注级别和事件名。
- 在工作台内打开统计与绘图，返回后可继续原对话，计算结果也会保留。修复 Windows 桌面窗口关闭后服务偶尔未退出的问题。切换工作区、清空对话或停止接收时，过期回答不会覆盖当前草稿。

### Windows 安装与更新

下载 `SuperMedicine.Beta0.6.1.zip` 和同名 `.sha256` 文件，核对校验值后完整解压。原生版直接打开 `SuperMedicineNative.exe`。已有 Python 工作区请运行 `SuperMedicineInstaller.exe`，再从安装目录打开 `SuperMedicineGUI.exe`。两个桌面入口均需要 Microsoft Edge WebView2。

[安装与更新](docs/guides/INSTALL.md) · [对话与阅读器](docs/guides/WEB.md) · [English guide](README.md) · [MITNC-1.0](LICENSE) · [第三方许可](THIRD_PARTY_NOTICES.md)

## [Beta0.6.0]

### 阅读与分析

- **论文阅读器**　左栏显示原文，右栏保留对话。选中段落后可围绕选文提问，点击回答中的引用可回到原页。扫描件请先识别文字。
- **研究记录**　按类别或关键词筛选实验记录模板。两版都支持 JSON 导入导出，原生版还可将记录存入工作区、搜索历史记录并检查编辑冲突。
- **统计分析**　修正生存分析的删失风险集、Log-rank 概率和 Cox 估计。请用原始数据复算旧版相关结果。
- **工作区**　切换项目时，草稿和延迟返回的回答跟随原项目。更新安装失败时，安装器可恢复原有程序文件。

### Windows 版本选择

核对 `SuperMedicine.Beta0.6.0.zip` 与同名 `.sha256` 文件后完整解压。两个桌面入口都需要 Microsoft Edge WebView2。

| 用途 | 入口 |
| --- | --- |
| 直接使用原生工作台 | 打开 `SuperMedicineNative.exe` |
| 继续使用 Python 工作区 | 运行 `SuperMedicineInstaller.exe`，再打开安装目录中的 `SuperMedicineGUI.exe` |
| 使用兼容版命令行 | 运行 `dist/SuperMedicine.exe` |

两版分别存储数据。迁移前请先备份，按[文献库迁移指南](docs/guides/INSTALL.md#native)导入论文。密钥、对话和检查点留在原工作区。

[中文指南](docs/guides/WEB.md) · [English guide](README.md) · [MITNC-1.0](LICENSE) · [第三方许可](THIRD_PARTY_NOTICES.md)

## [v0.6.0] - 2027-01-01

This historical tag introduced the portable Rust workbench, the two-pane paper reader and the revised Windows distribution. The Beta series uses the naming convention in the [release guide](docs/architecture/release-architecture.md).

## [Beta0.5.0] - 2026-07-26

- Added the Chinese desktop and Web workspaces, tool and record views, progress reporting and a packaged GUI self-test.
- Replaced Textual with OpenTUI 0.4.3 and an authenticated NDJSON bridge. Expanded mouse, focus and scrolling tests.
- Required Harness and RAG for research tasks. Added PDF indexing, BM25 evidence, health checks and traceable retrieval decisions. Single-agent operation became the default.

## [Beta0.4.2] - 2026-06-07

Bundled the Bun bridge, OpenTUI 0.4.1, keyboard navigation, the npm lockfile and dependency notices with Python `0.4.2b0`.

## [Beta0.4.1] - 2026-05-31

Unified interactive setup and the Windows installer layout. Added generation previews, log following and redacted diagnostics. Python `0.4.1b0`.

## [Beta0.3.6] - 2026-05-29

Added custom providers, API format detection and overrides, token usage on the dashboard and a dark terminal theme. Python `0.3.6b0`.

## [Beta0.3.5] - 2026-05-29

Added a Chinese Textual interface and optional R/rpy2 survival analysis with missing-dependency reports. Documented CLI paths and adapters. Python `0.3.5b0`.

## [0.1.0-beta] - 2026-05-22

Connected CLI permissions, plugins, checkpoints, OpenCode and local Claude Code. Added citation formatting, reporting checklists, statistics prototypes, bilingual TF-IDF search, monitoring, environment overrides and CI. Fixed empty indexes, plugin exports and installer references.

## [0.1.0-alpha] - 2026-05-22

Introduced sessions, policies, events, configuration, agent orchestration, plugin interfaces, the CLI and the installation manifest with the first regression tests.
