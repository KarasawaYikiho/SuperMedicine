# 工作台 HTTP API

运行 `supermedicine web --port 0`，从终端读取 `http://127.0.0.1:<port>`。下表路径以 `/api/v1` 为前缀。所有 API 请求均带 `X-SuperMedicine: 1`。浏览器需要同源，Host 必须与监听地址一致。

<a id="authentication"></a>
## 认证

[启用 HTTPS](../guides/INSTALL.md#https) 后，每个 API 请求再提供一个 `Authorization: Bearer <token>` 请求头。密钥使用 32 至 512 个 ASCII 字符，可用字母、数字和 `-._~+/`，末尾可带 `=` 填充。填充计入长度上限，前面至少需要 32 个字符。

用 `GET /access` 验证连接。通过后返回 `{"authenticated":true}`。401 表示需要重新登录，403 表示来源、请求头或操作授权未通过。先核对提交结果再重试写入。访问密钥不替代工作区实例和资源修订号。

受保护服务开放研究与分析接口。本机管理接口 `/settings`、`/llm`、`/permissions`、`/multi-agent`、`/logs`、`/diagnose` 和 `/shutdown` 在此模式下返回 404。通过 `GET /status` 的 `model` 字段核对当前模型及修订号。

## 第一次请求

将端口换成终端实际输出的值。先读取工作区列表，再绑定所需的实例。

```powershell
$api = "http://127.0.0.1:8000/api/v1"
$headers = @{ "X-SuperMedicine" = "1" }
Invoke-RestMethod -Uri "$api/health" -Headers $headers
$items = Invoke-RestMethod -Uri "$api/workspaces" -Headers $headers
$workspace = $items | Where-Object id -EQ "demo" | Select-Object -First 1
$headers["X-Workspace-Instance"] = $workspace.instance_id
Invoke-RestMethod -Uri "$api/workspaces/demo/papers" -Headers $headers
```

同名工作区删除后重建会获得新的 `instance_id`。切换时清除旧游标，重新取实例。不要在旧请求失败后自动把原数据写入新实例。

## 常用请求

| 方法和路径 | 作用 |
| --- | --- |
| `GET /health`、`GET /status` | 存储健康状态、模型状态和能力 |
| `GET /workspaces`、`POST /workspaces` | 列出或创建工作区 |
| `GET /workspaces/{ws}/search?q=term` | 返回来源、页码、段落和分数。加 `diagnostics=true` 后改为返回 `hits` 和检索统计 `diagnostics` |
| `GET /workspaces/{ws}/papers/{id}/pages/{page}` | 读取指定页的文字。可传 `imported_at` 核对导入版本 |
| `GET /workspaces/{ws}/papers/{id}/pages/{page}/preview` | 传入必填查询参数 `imported_at`，返回该页的 PNG 图像 |
| `GET /workspaces/{ws}/papers/{id}/original` | 获取原件 |
| `GET /workspaces/{ws}/papers/{id}/bookmarks` | 按页码和原文位置列出本篇书签 |
| `POST /workspaces/{ws}/papers/{id}/bookmarks` | 提交 `imported_at` 和 `page` 保存整页。保存选文时同时传入 `start_byte` 和 `excerpt` |
| `DELETE /workspaces/{ws}/papers/{id}/bookmarks/{key}` | 按书签的 `id` 移除一条标记 |
| `GET /workspaces/{ws}/collections`、`POST /workspaces/{ws}/collections` | 列出或保存证据集。保存时提交 `key` 和完整检索结果数组 `data` |
| `POST /workspaces/{ws}/collections/export` | 用 `key` 和 `id` 校验并导出来源 |
| `GET /llm/current` | 获取模型版本。发起问答前核对目标 |
| `GET /llm/providers`、`GET /llm/providers/{name}` | 读取配置名称、协议、地址、密钥状态及修订号 |
| `POST /llm/providers`、`POST /llm/switch`、`DELETE /llm/providers/{name}` | 保存并选用、切换或删除模型配置 |
| `POST /chat`、`POST /workspaces/{ws}/papers/{id}/ask` | 工作区问答和论文问答 |
| `POST /chat/context`、`POST /chat/context/clear` | 管理或清除对话上下文 |
| `GET /workspaces/{ws}/chat-archives`、`POST /workspaces/{ws}/chat-archives` | 列出或保存对话存档 |
| `POST /workspaces/{ws}/chat-archives/search` | 提交 `q` 和 `offset` 搜索标题、问题与回答 |
| `GET /workspaces/{ws}/chat-archives/{id}`、`DELETE /workspaces/{ws}/chat-archives/{id}` | 获取详情或删除存档。删除时提交 `{"confirm":"存档ID"}` |
| `GET /workspaces/{ws}/experiences`、`POST /workspaces/{ws}/experiences` | 列出或新建笔记。列表默认只含当前工作区，`include_general=true` 可加入通用笔记。新建需传 `confirm=true` |
| `GET /workspaces/{ws}/experiences/{id}`、`PATCH /workspaces/{ws}/experiences/{id}`、`DELETE /workspaces/{ws}/experiences/{id}` | 读取、编辑或删除笔记。编辑和删除需传原 `scope`、`revision`，删除还需在 `confirm` 中重复笔记 ID |
| `GET /workspaces/{ws}/experiences/{id}/source?revision={n}` | 读取当前修订的摘录位置。列表和单篇返回 `has_source`。无关联时返回 404，关联笔记的修订变化时返回 409 |
| `POST /workspaces/{ws}/experiences/suggest` | 根据 `summary` 在本地建议标签 |
| `POST /workspaces/{ws}/experiences/export` | `format` 可取 `json` 或 `md`。用 `id` 和 `revision` 选择单篇。包含通用笔记需传 `include_general=true` |
| `GET /workspaces/{ws}/records`、`POST /workspaces/{ws}/records` | 搜索或新增记录，查询支持 `q` 和 `offset` |
| `GET /experiments?workspace_id={ws}` | 列出会话和命名表单。指定 `session_file` 和可选 `revision` 读取快照 |
| `POST /experiments/{session_file}/submit?workspace_id={ws}` | 按修订号提交表单或复核意见 |
| `POST /analysis` | 运行统计请求，参数与 `supermedicine analyze` 相同 |
| `POST /figure`、`POST /standards` | 提交含 `action` 和 `params` 的对象 |
| `GET /permissions`、`GET /diagnose` | 查看路径策略和本地诊断 |
| `GET /diagnose/install` | 读取安装方式、文件核对结果和内嵌资源状态 |
| `GET /diagnose/config` | 查看配置来源 `sources`、生效环境项 `env_override_keys` 和未采用的设置 `ignored_env` |
| `GET /logs`、`GET /logs/{name}` | 列出报告并读取脱敏日志。支持 `session_id`、`level`、`source`、`event`、`limit` 和 `after` |
| `POST /logs` | 写入 `message`，可选 `level` 和 `session_id`。服务端生成事件、来源和时间 |

新建摘录笔记时，`scope` 为 `workspace`，`title` 是笔记标题，`summary` 是可选批注。`source` 对象包含 `instance_id`、`paper_id`、`imported_at`、`updated_at`、`title`、`page`、`start_byte` 和 `excerpt`。其中 `title` 是论文题名，页码从 1 开始，`start_byte` 是页内从 0 开始的 UTF-8 字节偏移。保存时按原位置核对 1 至 4,000 字的选文。返回原文接口提供相同结构。

读取原文时，`source?revision=2` 只返回定位对象。加上 `&include_page=true`，响应包含 `source`、`paper` 和 `text`，分别为定位对象、阅读器所需书目信息和该页完整文字。三者在同一事务中核对，独立于论文的标签和私人笔记。

笔记导出的 JSON 响应为数组，Markdown 响应包含 `content`、`count` 和 `format`。文件由客户端保存。导出保留引文和批注，省略内部定位信息。单篇修订不匹配时返回 409。

PDF 预览的响应头 `X-PDF-Preview` 取值为 `ok`、`bundled-font`（使用内置字体）或 `incomplete`（部分内容可能缺失）。从文献详情读取 `imported_at` 并按查询参数编码。工作区或导入版本变化时返回 409，同时有其他页在渲染时返回 429，超时返回 504。

书签使用从 1 开始的页码和从 0 开始的 UTF-8 字节偏移。`imported_at` 来自当前文献元数据。服务端核对原文，重复保存同一位置返回相同书签。读取时，`excerpt` 为空字符串表示整页，为 `null` 表示该位置与当前正文不符。

## 模型配置

创建时向 `POST /llm/providers?create_only=true` 发送 `provider`、`model`、`base_url`、`api_format`。更新、切换和删除时，在对应地址末尾加 `?expected_revision=` 和目标条目的 `revision`。保存与修订校验在同一个事务中完成。版本不符时返回 `409 model_changed`，先刷新再人工核对。省略条件参数会沿用旧客户端的写入语义。

`api_format` 支持 `openai`、`responses`、`openrouter`、`anthropic` 和 `ollama`。原生 Ollama 接受回环地址，路由为 `/api/chat`，不接受密钥。更换带密钥的服务地址或协议时，必须提交新密钥或指定 `clear_api_key: true`。`invalid_config: true` 表示原配置需重填，地址和模型不会回显。

本机 `GET /diagnose/config` 返回 `credential_storage`，可取 `windows_dpapi_user`、`model_key_file` 或 `unavailable`。若提供商的 `key_locked` 为 `true`，先核对密钥保护设置或重新输入密钥。受保护的跨设备工作台不提供这些管理接口。

| 读取 Ollama 已安装模型 | 目标 |
| --- | --- |
| `GET /llm/ollama/models` | 固定请求 `http://127.0.0.1:11434/api/tags`，不接受地址参数 |
| `GET /llm/providers/{name}/models?expected_revision={revision}` | 使用已保存的本机 Ollama 配置和代理路径，读取前后核实修订号 |

响应中的 `models` 是数组。每项包含 `name` 和可选的字节数 `size`。指定提供商时还会返回顶层 `revision`。读取操作不发送密钥、不切换服务。只在用户主动打开列表时请求。

## 工作区工具

以下路径以 `/api/v1/workspaces/{ws}` 开头，均需 `X-Workspace-Instance`。内置工具的 `id` 可由 `GET /api/v1/tools/scan` 查询。

| 方法和路径 | 用途 |
| --- | --- |
| `POST /tools` | 提交 `{"selections":["stats.descriptive"]}` 添加工具。已停用的工具需通过设置恢复 |
| `GET /tools/state` | 列出全部已添加的 Rust 工具，包括停用项 |
| `GET /tools/rust/{id}/state` | 获取当前修订号、模式、说明和示例 |
| `POST /tools/rust/{id}/state` | 提交 `expected_revision`、`enabled` 和 `preview_only` 修改模式 |
| `GET /tools/history?id={id}&limit=8` | 倒序读取设置变更。省略 `id` 可查看整个工作区。条数默认为 50，范围为 1 至 512 |
| `POST /tools/rust/{id}/prepare` | 提交 `dry_run: true`、`parameters` 和 `expected_revision` 预检 |
| `POST /tools/rust/{id}/run` | 确认后提交 `parameters`，将预检返回的 `revision` 填入 `expected_revision`。仅预检模式拒绝计算 |
| `GET /external-tools` | 列出 Python 和 R 工具的摘要、启停状态和修订号 |
| `GET /external-tools/{language}/{id}` | 读取工具清单和快照标识 |
| `POST /external-tools/{language}/{id}/prepare` | 提交 `digest`、`revision` 和 `request`。其中 `request` 与命令行预检的 JSON 相同 |

例如，先从设置读取 `revision`，用它填写预检的 `expected_revision`。核对预检返回的 `revision` 与工作区后，再决定是否计算。

```json
{"dry_run":true,"expected_revision":"<revision>","parameters":{"data":[7,11,15]}}
```

工具状态改变后，重新读取设置并确认输入。外部工具的网页预检不产生脚本执行确认值。

## 流式问答

`POST /chat` 使用 JSON 字段 `workspace_id`、`message`、`expected_revision`。最后一项来自当前模型状态。`agent_mode` 可取 `single` 或 `multi`。远程模型需要当次明确同意 `allow_remote`。阅读器额外绑定文献、页码和选文。

如需流式响应，生成新的 UUID v4 作为 `request_id` 并设置 `Accept: application/x-ndjson`。按换行解析 UTF-8 对象，网络块可能跨行或拆开字符。

| `type` | 客户端处理 |
| --- | --- |
| `phase` | 更新检索、生成、接收、复核或压缩进度 |
| `delta` | 按顺序追加已复核的 `text` |
| `done` | 读取 `result` 中的来源、用量和新上下文，完成本轮 |
| `error` | 停止拼接并显示 `error.message` |

`receiving` 表示最终回答请求收到 HTTP 200 的首个非空数据块。该块可能是保活消息或元数据。阶段事件只含 `type` 和 `phase`，正文从 `delta` 开始。协作模式可能多次出现 `reviewing`。自动压缩按需要出现 `compacting`。

连接提前结束时保留草稿，等待用户重试。只有收到 `done` 后再更新游标。普通 JSON 响应直接包含完整正文。

为每个对话分支单独保留 `result.context.cursor`。首轮传 `"conversation":{"cursor":null,"budget":4096,"auto":true}`，续问时使用所选分支的游标。历史预算为 1,024 至 8,192 Token。服务在内存中最多保留 128 个快照，每个最多两小时。

阅读器在 `conversation.imported_at` 传入打开论文时的导入时间，首轮、编辑和重试都沿用原值。论文已删除再导入时返回 `409 paper_changed`，重新打开论文后再提问。工作区问答省略此字段。

`POST /chat/context` 使用 `action` 值 `compact` 压缩当前分支。`POST /chat/context/clear` 接收 `workspace_id`、可选的 `paper_id` 和 1 至 128 个 `cursors`，撤销同范围内对应的分支族。遇到 `context_expired` 时保留草稿，待用户选定新对话后重新检索。

## 对话存档

保存时提交标题和按时间排序的已完成问答。以下示例包含一条从第一轮继续的回答。

```json
{
  "title": "结果核对",
  "turns": [
    {"question": "结果在哪里？", "answer": "见表 1。", "sources": [{"title": "论文甲", "page": 3}]},
    {"question": "表格在哪一页？", "answer": "第 3 页。", "parent": 1, "starred": true}
  ]
}
```

`parent` 从 1 开始，只能指向之前的问答。另可传入阅读器页码 `page` 和重新生成标记 `regenerated`。存档不接收上下文游标、选文、密钥或模型原始响应。返回的 `verified` 为 `false`，表示这是一份用户保存的文本。存档 ID 无法用于续问。

列表按保存时间倒序，每页 20 份，返回 `items`、`total`、`offset` 和 `limit`。每份最多 128 轮、2 MiB，每个工作区最多 128 份、合计 32 MiB。

## 错误与修订

失败结果包含 `error.code` 和 `error.message`。遇到 409 时重新读取工作区、资源或模型版本，提示用户核对当前修改。403 表示来源或授权检查未通过。422 表示输入无效。429 表示本机任务槽已满或触发限流。

`POST /shutdown` 需要启动时显式传入 `--allow-shutdown`。桌面窗口拥有自己的服务生命周期。网页可查看和预检已导入的脚本。本机 CLI 和终端工具清单都能核对并导入脚本，执行需在 CLI 单独授权。
