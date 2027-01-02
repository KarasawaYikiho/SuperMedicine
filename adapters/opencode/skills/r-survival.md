---
name: supermedicine-r-survival
description: 复核生存分析
---

# 复核生存分析

技能标识 `r-survival` 与原动作名保持兼容。内置算法由 Rust 执行。将 `{"action":"r.survival.km","times":[5,10,15,20,25],"events":[1,1,0,1,0]}` 传给 `supermedicine analyze` 的标准输入。

写明时间起点、单位和结局。用 1 表示事件，0 表示删失。核对每个时点的风险集。`r.survival.logrank` 接收 `times1`、`events1`、`times2`、`events2`。`r.survival.cox` 的 `covariates` 按列组织，每列须与随访记录逐行对应。解释风险比前核对比例风险假设。

如需外部模型复核，请先确认服务地址和允许发送的内容。移除凭据和可识别记录，保留待人工复核的问题。宿主报告 `degraded` 时，内部角色尚未执行任务。
