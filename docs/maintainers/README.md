# 维护手册

从用户操作定位应用服务，再选择覆盖相同输入和输出边界的检查。

| 维护任务 | 参考 |
| --- | --- |
| 追踪命令、网页、终端和安装入口 | [入口](entrypoints.md) · [仓库目录](repository-map.md) |
| 检查数据范围、事务和授权 | [架构](../architecture/ARCHITECTURE.md) · [问答流程](../architecture/runtime-pipeline.md) |
| 对照历史能力和替代实现 | [功能清单](feature-parity.md) |
| 重现检查和更新依赖 | [质量检查](quality-gates.md) |
| 定位某次 CI 使用的提交与归档 | [工作流](ci-workflows.md) · [发布架构](../architecture/release-architecture.md) |

变更说明应写明影响范围、验证的提交、操作系统、可复现的输入与实际结果。把排查用的私有数据、日志和临时文件留在仓库之外。
