# 命令行示例

运行 `supermedicine --help` 查看入口。各级命令都可加 `-h` 查看摘要，或用 `--help` 查看详细参数。例如 `supermedicine llm add --help` 会列出模型服务设置。Windows 解压目录中请将 `supermedicine` 换成 `.\SuperMedicine.exe`。本页采用 PowerShell 和虚构数据。

## 建立可复查的文献库

在空目录运行以下命令。使用从未创建过的工作区 ID。

```powershell
supermedicine -w demo workspace init --name "资料核对"
"Quartz marker appears in two notes." | Set-Content -Encoding utf8 -LiteralPath .\demo.txt
supermedicine -w demo paper import .\demo.txt
supermedicine -w demo paper search quartz --diagnostics
supermedicine -w demo collection store markers --query quartz --limit 5
supermedicine -w demo collection retrieve markers
supermedicine -w demo collection export markers | Set-Content -Encoding utf8 .\markers.json
```

`--diagnostics` 返回当前工作区的索引段落数、检索词覆盖情况和截断前的命中数。不带该选项时直接返回段落列表。集合在当前工作区内按名称查找。重新导出时会核对原件和段落。删除集合需要 `collection list` 返回的集合 ID，来源论文会保留。

## 核对配置来源

运行 `supermedicine diagnose config` 查看当前配置。程序按 `--data-dir`、`SM_DATA_DIR`、系统默认目录的顺序选择数据目录。模型服务可从本机设置、`SM_CONFIG` 指向的 YAML 或进程环境读取。报告列出来源，隐藏实际路径、模型地址和密钥。

要检查单个设置，可按环境变量名查询。键名忽略大小写，允许省略 `SM_`，连字符和下划线等价。运行 `supermedicine diagnose --help` 查看支持的键。

```powershell
supermedicine diagnose config --key rag-top-k
supermedicine diagnose config --key SM_LLM_API_KEY
```

`source` 表示实际来源，`applied` 表示查询的环境变量是否生效，`reason` 解释未生效原因。只有下表五项返回 `effective_value`。例如配置文件限制为 3 段、环境变量指定 9 段时，报告仍显示 3，原因为 `would_relax_limit`。

以下选项可临时收紧配置文件或默认值中的限制。无效输入会报错。设置相同或更宽松的值时，报告的 `ignored_env` 会列出原因。

| 环境变量 | 默认值 | 可调整方向 |
| --- | --- | --- |
| `SM_RAG_TOP_K` | 6 | 减少检索段落数，至少 1 条 |
| `SM_RAG_MAX_CONTEXT_CHARS` | 12000 | 减少来源字符数，0 表示跳过摘录 |
| `SM_RAG_MIN_SCORE` | 0 | 提高最低检索得分 |
| `SM_AGENTS_MAX_STEPS` | 4 | 减少最大步骤数，至少 1 步 |
| `SM_AGENTS_MAX_RETRIES` | 3 | 减少恢复重试次数，最低为 0 |

## 选择模型并提问

如果已在本机启动兼容 OpenAI 的模型，请把 `local-model` 换成服务列出的实际名称。

```powershell
supermedicine llm add local --model local-model --base-url http://127.0.0.1:1234/v1
supermedicine llm switch local
supermedicine llm status
supermedicine -w demo run "Where is the quartz marker mentioned?"
supermedicine -w demo history --runs
```

运行 `llm models` 查看默认 Ollama 服务的已安装模型。将 `local-model` 替换成列表里的完整模型名。

```powershell
supermedicine llm models
supermedicine llm add local-ollama --api-format ollama --base-url http://127.0.0.1:11434 --model local-model
supermedicine llm models local-ollama
supermedicine llm status
```

Ollama 原生接口使用本机回环地址，支持自定义端口和代理前缀。已有 OpenAI 兼容配置可以继续使用 `http://127.0.0.1:11434/v1`。如果代理需要密钥，请选择它支持的兼容协议并核对上游。

要切换已保存服务的模型，先运行 `supermedicine llm models local-ollama`，再把模型全名和返回的修订号填入以下命令。保存前会再次核对列表。

```sh
supermedicine llm models local-ollama --select MODEL --revision REVISION --confirm local-ollama
```

远程服务使用 HTTPS。添加密钥时用 `--key-stdin` 从标准输入读取一行，最多 4096 个可见 ASCII 字符，不含空格。清除旧密钥用 `--clear-api-key`。提问时需要明确授权 `--allow-remote`。可用 `--agents multi` 为一次请求开启多角色复核。若一次请求中断，用原问题和相同配置加 `--resume` 请求恢复。

<a id="model-import"></a>
## 保存环境中的模型配置

默认启动只在本次进程中使用环境配置。如果要把一条服务配置保存到本机并选中，在未设置 `SM_CONFIG` 的新终端中指定完整的服务名称、模型和地址。以下示例使用无密钥的本机服务。

```powershell
$env:SM_LLM_PROVIDER = "local-demo"
$env:SM_LLM_MODEL = "local-model"
$env:SM_LLM_BASE_URL = "http://127.0.0.1:1234/v1"
$env:SM_LLM_API_FORMAT = "openai"
supermedicine init --import-llm-env
```

关闭该终端，在新终端执行 `supermedicine llm show local-demo` 核对。已有同名服务会保留。远程服务还需通过安全的环境配置提供 `SM_LLM_API_KEY`。Linux 和 macOS 先[设置密钥文件](../guides/INSTALL.md#model-keys)。

## 读取对话存档

在[对话列表](../guides/WEB.md#对话存档)保存一份存档。运行以下命令查找它，将 `ID` 换为列表中对应的 `id`。

```powershell
supermedicine -w demo archive list --query quartz
supermedicine -w demo archive show ID
supermedicine -w demo archive export ID -o .\conversation.md
```

列表每次返回 20 份。加 `--offset 20` 查看下一页。导出使用新文件名，省略 `-o` 时直接输出 Markdown。删除单份存档用 `supermedicine -w demo archive delete ID --confirm ID`，两处 ID 必须相同。

## 保存笔记和普通记录

```powershell
'{"title":"Review","summary":"Verify the two references.","tags":["demo"],"confirm":true}' | supermedicine -w demo experience add
supermedicine -w demo experience list
supermedicine -w demo experience export --format md --output .\review.md
'{"format":"supermedicine.record/1","template":"custom","title":"Weekly review","fields":{"results":"Two documents checked."}}' | supermedicine -w demo experiment-record add
supermedicine -w demo experiment-record list
supermedicine -w demo experiment start --protocol custom --session-id review01
supermedicine -w demo experiment show --session-file review01
```

导出笔记默认选择当前工作区，加入 `--include-general` 可包含通用笔记。使用 `--id ID --revision N` 固定单篇修订。省略 `--output` 时写到标准输出，指定文件时请使用新文件名。

在阅读器保存摘录后，用 `experience list --linked` 筛选仍关联原文的笔记。从列表取出 `id` 和 `revision`，核对所选位置。

```powershell
supermedicine -w demo experience list --linked
supermedicine -w demo experience source ID --revision N
```

返回结果包含论文题名、页码、页内 UTF-8 起始字节和引文。若笔记已经修改，请重新查看列表并核对修订号。

选择 `experiment-record` 直接编辑记录。需要跟踪草稿、送审、退回和归档时使用 `experiment`。每次提交前读取最新 `revision`。复核和归档时填入复核人及意见。

## 分析和绘图

```powershell
'{"action":"stats.descriptive","data":[1,3,5]}' | supermedicine analyze
'{"action":"stats.ttest","group1":[2,5,8],"group2":[4,6,9]}' | supermedicine analyze
'{"kind":"line","x":[1,2,3],"series":[{"name":"Score","values":[2,5,4]}],"formats":["svg"]}' | supermedicine figure
```

第一条命令的均值为 3，样本标准差为 2。图表返回值包含复核结果。检查 `status` 和 `output.audit` 后再使用 `output.svg`。

可用 `supermedicine figure figure-check.audit --file .\plot.png` 检查已有图片。文件上限为 1.5 MB。用 `figure.workflow --file` 读取 CSV、TSV 或已保存的图表规格，使用 `figure-layout.labels` 对结构化面板重新编号。

## 查看日志和检查任务

```powershell
supermedicine log write --session-id review01 --level INFO --message "开始核对"
supermedicine log show --session-id review01 --json
supermedicine log follow --file session-review01.json --once
supermedicine -w demo history --monitor
```

`log show` 和 `log view` 在终端逐行显示。重定向时返回一个 JSON 字符串，加 `--json` 可获取条目数组和游标。

跟随日志时可用 `--after` 从上次游标续读，用 `--source`、`--level`、`--event` 缩小范围。`--file` 选择 `log list` 中的报告。导入旧日志使用 `log migrate --file .\old.log --confirm`，原文件保持不变。

从 `history --runs` 取任务 ID 后，用 `supermedicine -w demo harness checkpoint --task-id UUID` 查看各次尝试。任务记录完整和任务成功是两个独立结果。

使用 `harness audit --file .\audit.jsonl` 或 `harness performance --stdin` 单独汇总外部记录。输入为 UTF-8 JSONL，上限 8 MiB。离线汇总不写入工作区。

## 使用内置工具

```powershell
supermedicine tool scan
supermedicine -w demo tool add stats.descriptive
'{"data":[1,3,5]}' | supermedicine -w demo tool prepare stats.descriptive
'{"data":[1,3,5]}' | supermedicine -w demo tool run stats.descriptive
```

`prepare` 校验本次参数。`run` 在指定工作区执行已启用的 Rust 方法。

将描述统计改为仅预检，并查看最近八条变更。

```powershell
$state = supermedicine -w demo tool state stats.descriptive | ConvertFrom-Json
supermedicine -w demo tool configure stats.descriptive --expected-revision $state.revision --enabled true --preview-only true
supermedicine -w demo tool history --id stats.descriptive --limit 8
```

再次更改前先读取最新修订号。恢复计算用 `--enabled true --preview-only false`。停用时将 `--enabled` 设为 `false`，并明确指定保留的预检设置。`tool state` 列出全部已添加项，包括停用项。每个工作区保留最近 512 条设置变更。

<a id="external"></a>
## 导入 Python 或 R 工具

选择可信目录，查看 `tool.yaml` 和入口脚本，按清单准备本机解释器和依赖。以下示例在含 `external-tools` 的目录运行。

```powershell
supermedicine tool scan --folder .\external-tools --language python
$folder = ".\external-tools\python_data_analysis"
$info = supermedicine external inspect $folder | ConvertFrom-Json
$info.manifest
$info.digest
```

核对名称、入口和摘要后，导入该版本并预检一份输入。

```powershell
supermedicine -w demo external import $folder --digest $info.digest
$body = '{"parameters":{"tool-kind":"descriptive"},"input":"score\n1\n3\n5\n"}'
$plan = $body | supermedicine -w demo external prepare python python-data-analysis | ConvertFrom-Json
$plan
```

检查 `arguments`、依赖和运行环境。预检不启动脚本。下列命令以当前用户权限运行脚本，脚本可以访问文件和网络。脚本、工作区、解释器或参数更改后请重新预检。

从 Beta0.6.20 或更早版本升级后，请重新预检含小数的参数。新版保留了旧版可能舍入的末位，实际参数改变时旧确认值会失效。

```powershell
$body | supermedicine -w demo external run python python-data-analysis --approval $plan.approval --allow-user-code
```

| 工作内容 | Python | R |
| --- | --- | --- |
| 表格分析 | [Python 数据分析](../../external-tools/python_data_analysis/README.md) | [R 数据分析](../../external-tools/r_data_analysis/README.md) |
| 热图 | [按输入顺序绘制](../../external-tools/heatmap/README.md) | [聚类热图](../../external-tools/r_heatmap/README.md) |
| UMAP | [umap-learn](../../external-tools/umap/README.md) | [R umap](../../external-tools/r_umap/README.md) |
| 自定义表格工具 | 可复用数据分析工具的清单格式 | [R 模板](../../external-tools/r_template/README.md) |

用 `tool list --all` 查看已启用的 Rust 工具和已导入的脚本，或用 `tool list --language r` 按语言筛选。`external list` 显示脚本的启停状态、内容摘要和修订号。[停用、替换和移除脚本](../../external-tools/README.md#更新和移除)

## 终端阅读论文

运行 `supermedicine tui` 后选择工作区。在「论文库」输入 `#2` 打开列表中第二篇论文，输入 `#2 8` 直接查看第 8 页。在「检索原文」搜索后，输入 `#2` 跳到第二条命中所在段落。编号随列表变化，论文更新后请重新检索。

在「研究笔记」找到标有「原文 #1」的摘录，输入 `#1` 并按 Enter，可回到选文位置。按 Esc 返回并刷新笔记列表。普通笔记和通用笔记没有原文编号。

阅读时按 N 开始摘录，按 ↑ 或 ↓ 选行，按住 Shift 再按方向键扩选。可直接输入批注。Windows 按 F4 保存，Linux 和 macOS 按 Enter 保存。摘录限当前阅读分段内的 4000 个字符，保存到当前工作区。有批注时，连续按两次 Esc 才会放弃。

| 按键 | 操作 |
| --- | --- |
| ←、→ | 上一页、下一页 |
| ↑、↓、PageUp、PageDown、滚轮 | 滚动原文 |
| N | 选择原文，添加摘录笔记 |
| B | 添加或移除整页书签。Windows 再按 F4 确认，Esc 取消 |
| M | 打开整页书签列表，用 ↑、↓ 选择，Enter 跳转 |
| F1 | 打开帮助，按 Esc 回到原来的阅读或检索位置 |
| Esc | 从书签返回原文，或从原文返回之前的列表位置 |

终端显示论文文字。查看 PDF 原版图表、扫描件和选文书签时，请打开桌面或网页阅读器。

## 在终端工作台操作

运行 `supermedicine tui`，按 Ctrl+K 搜索页面。底栏显示当前可用的按键。

| 操作 | Windows | Linux 和 macOS |
| --- | --- | --- |
| 发送问题或执行斜杠命令 | F4 | Enter |
| 问答换行 | Enter、Ctrl+J 或 Shift+Enter | Ctrl+J 或 Shift+Enter |
| 写入笔记、导入论文、提交模型表单或确认变更 | F4 | Enter |
| 打开页面、检索、跳转到已有书签 | Enter | Enter |

按提示输入 `YES`，删除工作区时输入完整 ID，再按对应的确认键。确认内容用掩码显示，选择存档问题时显示轮次数字。按 Esc 取消。

在「模型配置」输入 `+名称` 新建，或输入 `edit 名称` 修改。需要设置密钥时先输入 `set`，等隐藏输入框出现再粘贴单行密钥。输入已有服务名称时，先核对模型、本机或远程类型与地址，再输入 `YES` 确认切换。若另一窗口已更新该服务，请重新选择。

输入 `ollama 名称` 新建默认本机服务，或用 `edit 名称` 编辑已保存的 Ollama 配置。在模型名称一栏按 F3，使用 ↑、↓ 或翻页键浏览。按 Enter 核对模型和地址，输入 `YES` 后确认保存并选用。Esc 返回原输入。

在「工具清单」输入 `list rust`、`list python` 或 `list r`。输入 `inspect 目录` 预览本机脚本，核对摘要后手动输入 `YES` 导入。按 Esc 取消。运行脚本仍需通过本机命令行单独授权。

输入 `+stats.descriptive` 添加内置工具，`show rust stats.descriptive` 查看详情。`set rust stats.descriptive preview` 开启仅预检，`normal` 取消该限制。`off` 和 `on` 单独控制启停，保留预检设置。输入 `history rust stats.descriptive` 查看最近 20 条变更。

在「证据问答」输入框中使用以下操作。

| 按键或命令 | 操作 |
| --- | --- |
| Ctrl+N、`/new` | 新建对话。编辑中用 Ctrl+N 保留原草稿 |
| F3、`/chats 关键词` | 在列表和正文之间切换，按名称、草稿或近期问答搜索 |
| Alt+←、Alt+→、`/switch 2` | 按编号切换对话 |
| `/rename 日期复核`、`/pin` | 改名或切换置顶 |
| `/history`、`/find 关键词`、Ctrl+R | 查看或搜索最近八轮。输入框为空时，Ctrl+R 调回最近的匹配问题。要执行斜杠命令，先清空调回的内容再手动输入 |
| `/save 标题` | 保存最近八轮到工作区。核对轮次范围后手动输入 `YES` |
| `/archives 关键词`、`/archive 2` | 搜索存档，按列表编号打开。省略关键词可查看全部 |
| 存档详情中按 Ctrl+R | 输入问答编号，按 F4（Windows）或 Enter（Linux、macOS）将问题复制到新对话。原草稿保留，编辑后再发送 |
| `/prev`、`/next`、`/back` | 在列表或长正文中翻页，返回原检索列表。用 `/history` 回到当前问答 |
| `/context`、`/compact` | 查看用量和摘要，压缩较早轮次 |
| `/clear`、`/delete 2` | 清空当前问答或删除指定对话，手动输入 `YES` 确认 |
| Esc、空格、F2 | 取消请求，跳过已复核回答的显示动效，展开或收起详情 |

终端进程可同时保留 16 个有内容的工作区，每个工作区最多 32 个对话。达到上限时先移除不再需要的对话。退出前保存需要长期保留的内容。
