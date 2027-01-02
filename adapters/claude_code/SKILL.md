---
name: supermedicine
description: Check local Claude Code availability and preview or send an explicitly authorized request.
---

# SuperMedicine 与 Claude Code

先运行 `supermedicine adapter --platform claude-code capabilities`，查看 `result.runtime.available`。检查仅查找 PATH 上可执行的原生 Claude Code 命令。Windows 使用 `claude.exe`。本机缺少命令时，其他平台仍可使用。

## 预览

以下示例使用虚构文字。预览不会发送提示词，也不会在结果中回显原文。

```powershell
'{"prompt":"Summarize the fictional example.","dry_run":true}' | supermedicine adapter --platform claude-code tool-call claude.invoke
```

## 发出请求之前

请用户确认项目目录、当前 Claude Code 账号和允许发送的数据。外部 CLI 的账号和服务地址可能与工作台配置不同。移除可识别记录、密钥、内部地址和原始日志。工作台单独管理 OpenAI、Responses、Anthropic、OpenRouter 和本机 Ollama 的模型设置。

获得授权后，宿主在 `tool-call claude.invoke` 之前传入 `--project-dir <项目绝对路径> --allow-claude`。向标准输入提供包含 `prompt` 或 `task` 的 JSON 对象。Claude Code 通过标准输入接收文本，内置工具和斜杠命令均禁用。默认超时 30 秒，最长 120 秒。

检查 `status` 和 `error_code`。缺少运行程序时返回 `runtime_unavailable`，未授权时返回 `permission_denied`，含疑似凭据的内容会被拒绝。不要将超时或外部命令失败报告成已完成的分析。对可能含凭据的输出显示 `<redacted>`。

本接口只提供运行环境检查、说明和单次授权调用。Claude Code 的原生技能加载及子代理分发不可用。
