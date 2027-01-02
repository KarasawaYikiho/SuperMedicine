---
name: supermedicine-python-stats
description: 复核统计结果
---

# 复核统计结果

技能标识 `python-stats` 用于兼容原宿主。工作台的内置计算由 Rust 完成。将 `{"action":"stats.descriptive","data":[1.2,2.3,3.1,4.0,5.2]}` 传给 `supermedicine analyze` 的标准输入。

核对观察单位、重复测量、配对关系和缺失记录。`stats.ttest` 使用 `group1` 和 `group2` 做独立样本 Welch 检验。`stats.anova` 使用 `groups`。`stats.regression` 要求 `x` 和 `y` 逐行对应。报告样本量、单位、假设、排除理由和估计不确定性。

如需外部模型复核，请先确认服务地址和允许发送的内容。移除凭据和可识别记录，保留待人工复核的问题。宿主报告 `degraded` 时，内部角色尚未执行任务。
