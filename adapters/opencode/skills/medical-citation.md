---
name: supermedicine-medical-citation
description: 核对并格式化引用
---

# 核对并格式化引用

从原始文献中核对题名、作者、期刊、年份和页码。将已核实的记录放入 `sources`，用 `source_id` 指明本次引用。向 `supermedicine standard standard.citation.ama` 或 `supermedicine standard standard.citation.vancouver` 的标准输入提供 JSON。

示例使用虚构记录。

```json
{"source_id":"ref-1","sources":{"ref-1":{"reference_type":"journal","authors":["Alex Example"],"title":"A sample report","journal":"Example Journal","year":2024,"volume":"12","pages":"4-7"}}}
```

找不到来源时请核对标识和文献记录。格式正确不能证明正文陈述已有证据支持。

如需外部模型复核，请先确认服务地址和允许发送的内容。移除凭据和可识别记录，保留待人工复核的问题。宿主报告 `degraded` 时，内部角色尚未执行任务。
