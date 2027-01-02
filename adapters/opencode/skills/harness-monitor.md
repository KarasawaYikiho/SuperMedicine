---
name: supermedicine-harness-monitor
description: 检查研究运行记录
---

# 检查研究运行记录

先运行 `supermedicine diagnose`，确认本地文献库和运行记录服务可用。在已授权的工作区使用 `supermedicine --workspace example history --runs` 查看运行结果，再用 `supermedicine --workspace example history --monitor` 汇总检查。

分别记录任务中断、检查点不可用、权限拒绝和正常完成。只在确定工作区、问题和证据范围均未变化后恢复中断的任务。检查最后一步的输出，保留仍需人工复核的项目。

如需外部模型复核，请先确认服务地址和允许发送的内容。移除凭据和可识别记录，保留待人工复核的问题。宿主报告 `degraded` 时，内部角色尚未执行任务。
