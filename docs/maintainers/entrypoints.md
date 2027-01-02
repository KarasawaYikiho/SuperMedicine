# 入口与行为

| 入口 | 调用路径 |
| --- | --- |
| `supermedicine` | 由 `src/main.rs` 进入 Clap。无参数在 Windows 请求桌面窗口。 |
| `supermedicine web` | 在回环地址启动 Axum，嵌入 WebAssembly 工作台。指定具体 IP 和完整凭据可启动[受保护的 HTTPS 服务](../guides/INSTALL.md#https)。 |
| `supermedicine tui` | 使用 Ratatui 和 Crossterm。`--dry-run` 检查初始化并输出运行状态。 |
| `supermedicine-gui` | Windows 窗口入口。`--self-test` 在临时目录执行自检。 |
| `supermedicine-installer` | 预览、安装、更新与卸载。`--self-test` 使用合成文件。 |
| `supermedicine-adapter` | 和 `supermedicine adapter` 共用宿主请求处理。 |
| `supermedicine-xtask` | 维护工具，负责版本、文档、许可、浏览器回归和归档校验。 |

## 输入与输出

工作区命令使用 `-w ID`。`--data-dir` 优先于 `SM_DATA_DIR`。显式命令行输入和交互式对话走同一应用服务。管道中的 `status` 和 `run` 默认返回 JSON，面向人的终端输出保留摘要。

环境配置可使用 `SM_CONFIG` 或 `SM_LLM_PROVIDER`、`SM_LLM_MODEL`、`SM_LLM_BASE_URL`、`SM_LLM_API_FORMAT`、`SM_LLM_API_KEY`。在命令行新增提供商时通过 `--key-stdin` 传入密钥。避免在命令历史、调试日志和 CI 输出中展开凭据。

`SM_CONFIG` 指向只读 YAML 文件，支持 `~/`。程序只读取明确支持的字段。环境配置在进程内生效。启动后可手动切换提供商。模型地址或协议变化时，原密钥不会跟随迁移。

运行 `supermedicine diagnose config` 或展开「系统诊断 → 配置来源」核对来源和未采用项。检索与任务的[环境限制](../examples/README.md#核对配置来源)只能收紧。显式旧库检查在应用初始化前执行，使用独立的只读内存副本核对结构。

本机模型或反代需要认证时，在相应配置中填写专用的 `api_key_env` 变量名。若完全通过环境变量配置需要认证的本机路由，请一起提供模型、完整地址和该服务专用的密钥。配置中的空 `api_key_env` 会关闭按提供商名称推导密钥变量的行为。

原生 Ollama 使用 `SM_LLM_API_FORMAT=ollama`，模型名填入 `SM_LLM_MODEL`，本机地址填入 `SM_LLM_BASE_URL`。该协议忽略通用 `SM_LLM_API_KEY`。旧版 Ollama 的 `openai` 配置继续使用兼容端点。

[命令行示例](../examples/README.md) · [HTTP API](../api/README.md)
