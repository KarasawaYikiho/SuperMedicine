# GitHub Actions

| 工作流 | 触发与职责 |
| --- | --- |
| `ci.yml` | 主分支、持续开发分支推送、面向主分支的拉取请求、手工调用和复用调用。并行验证源码、平台行为和 Windows 归档。 |
| `package-smoke.yml` | CI 调用或手工启动。Windows 生成并自测一个归档，Ubuntu 按制品 ID 下载并同源复验。 |
| `nightly.yml` | 复用完整 CI，检查默认分支与最新外部环境的兼容性。 |
| `release.yml` | 手工调用执行验证。仅上游新建匹配版本的 Beta 标签可进入写入任务。 |

## 阅读结果

先核对运行的 `head_sha`、触发事件和分支。`CI / Required Gate` 汇总源码检查、三平台矩阵和归档复验。某个任务失败时，从首次失败的具体步骤开始检查。取消的旧运行无法证明新提交的行为。

Linux 检查格式、依赖、WebAssembly 和真实无头 Chrome，并启用 Python、R 导入往返测试。Windows 覆盖桌面依赖和关闭默认功能后的命令行构建。macOS 检查原生测试。工作区使用锁文件和固定工具链。

## 分发权限

检查任务使用只读仓库权限。制品默认保留七天。发布任务只接受本次验证输出的制品 ID，在验证后才向发布工具提供写入凭据。手工检查与分支 CI 均不会创建标签或公开 Release。

[归档与发布细节](../architecture/release-architecture.md) · [本地复现](quality-gates.md)
