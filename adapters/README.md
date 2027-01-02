# SuperMedicine 宿主适配器

常规安装使用 `supermedicine adapter`。单独提供的 `supermedicine-adapter` 接受同样的参数。每次调用处理一个请求，结束时清除本次授权。运行前请确认宿主配置可信，尤其是可执行文件和外部账号。

## 选择宿主

| 命令 | 作用 |
| --- | --- |
| `supermedicine adapter list` | 查看三种平台注册信息，不探测外部程序 |
| `supermedicine adapter list --core-only` | 只查看默认独立模式 |
| `supermedicine adapter --platform opencode capabilities` | 检查技能和编排器状态 |
| `supermedicine adapter --platform claude-code capabilities` | 检查本地 Claude Code 命令是否可用 |
| `supermedicine adapter --platform opencode skill-load rag-query` | 读取随程序内置的检索说明 |
| `supermedicine adapter permissions` | 查看本次授权，不显示实际路径 |

在子命令之前设置平台和授权。独立模式可离线使用。OpenCode 的 [配置清单](opencode/plugin.json) 供能调用命令行的宿主读取，宿主需要自行连接此接口。只有 SuperMedicine 面向用户。Alpha、Beta、Gamma、Delta 是内部协作角色。

## 请求和结果

OpenCode 和 Claude Code 的 `capabilities` 在 `ai_provider.supported_api_formats` 中列出工作台协议。OpenAI、Responses、OpenRouter 和 Anthropic 可指定兼容服务。Ollama 原生接口限定本机回环地址，不接收密钥。宿主自己的账号和网络配置由宿主管理。

`tool-call <工具名>` 从标准输入读取一个 UTF-8 JSON 对象，大小上限为 1 MiB。`subagent-dispatch <角色>` 直接接收任务对象。命令行参数由宿主设置，JSON 内容不能授予权限。下面的示例只在内存中返回文字。

```powershell
'{"command":["echo","example"]}' | supermedicine adapter tool-call bash
'{"description":"核对示例文献"}' | supermedicine adapter --platform opencode subagent-dispatch beta
```

输出是一个 JSON 对象。命令行参数解析失败返回退出码 2。收到 JSON 后请判断 `status`，工具调用成功时读取 `result`，其余情况查看 `error_code`。独立模式的 `simulated=true` 只表示模拟分发。OpenCode 未接入编排器时返回 `degraded` 和本地角色说明。Claude Code 原生角色分发返回 `unavailable`。拒绝、输入错误、执行错误和超时分别以 `denied`、`error`、`runtime_error` 和 `timeout` 标示。

## 最小授权

| 操作 | 宿主参数 | 请求字段 |
| --- | --- | --- |
| 读取文本 | `--project-dir <绝对路径> --allow-read` | `read` 使用 `filePath` 和可选的行号 `offset`、行数 `limit` |
| 查找文件或文本 | 同上 | `glob` 使用 `path`、`pattern`。 `grep` 使用 `path`、正则 `pattern` 和文件筛选 `include` |
| 保存文本 | `--project-dir <绝对路径> --allow-write <指定文件>` | `write` 使用 `filePath`、`content`。保存会替换该文件的原文 |
| 编辑文本 | 同上 | `edit` 使用 `filePath`、`oldString`、`newString`，多处匹配须明确提供 `replaceAll=true` |
| 执行指定程序 | `--project-dir <绝对路径> --allow-command <程序绝对路径>` 后按顺序重复 `--allow-arg=<参数>` | `bash` 使用 `command` 数组，首项为同一程序的绝对路径，其余各项须逐一匹配。可指定项目内 `workdir` 和 `timeout` |
| 请求 Claude Code | 查看 [Claude Code 说明](claude_code/SKILL.md) | `claude.invoke` 使用 `prompt`、`dry_run` 和 `timeout` |

文件工具拒绝目录外路径、链接、隐藏条目、部分敏感配置和程序文件。单个文本文件上限为 1 MiB，搜索最多遍历 4096 个条目，文件匹配最多返回 200 条，文本匹配最多返回 100 条。外部程序默认超时 30 秒，最长 120 秒。内置 `echo` 不调用系统命令。授权外部程序后，该程序以当前用户身份运行，文件工具的目录限制无法约束它。不要将密钥放入命令行参数。

接入 OpenCode 时，Rust 宿主可向 `supermedicine::adapters::invoke` 传入实现 `Orchestrator` 的对象，并对当次请求明确设置 `--allow-task`。命令行本身不会自动启动编排器。未经授权，请勿把可识别的研究数据传给外部服务。
