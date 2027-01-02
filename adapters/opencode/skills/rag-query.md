---
name: supermedicine-rag-query
description: 检索并核对文献证据
---

# 检索并核对文献证据

在获得授权的工作区中运行 `supermedicine --workspace example paper search "follow-up" --limit 5`。保留来源编号、页码和命中片段，再用 `supermedicine --workspace example paper page <文献编号> <页码>` 回看原文。

区分没有匹配项、索引不可用和论文报告阴性结果。检索排名只帮助安排阅读顺序。逐条检查每个结论的支持证据、研究质量和局限性。需要查阅外部文献服务时，先核对允许发送的检索词。

如需外部模型复核，请先确认服务地址和允许发送的内容。移除凭据和可识别记录，保留待人工复核的问题。宿主报告 `degraded` 时，内部角色尚未执行任务。
