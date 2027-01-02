# 仓库目录

| 位置 | 职责 |
| --- | --- |
| `Cargo.toml`、`Cargo.lock`、`rust-toolchain.toml` | 工作区、依赖解析和编译目标 |
| `build.rs`、`web-ui/` | 构建 WebAssembly，维护交互、样式和表单数据 |
| `shared/endpoint.rs` | 原生和 WebAssembly 共用的接口格式、回环地址、代理路径与凭据检查 |
| `src/cli.rs`、`src/terminal/`、`src/desktop.rs`、`src/web/` | 四类客户端和协议边界 |
| `src/app/`、`src/research/` | 问答、上下文、权限、模型、检查点和监控 |
| `src/library/`、`src/journal.rs` | 论文、来源、迁移、笔记与持久化 |
| `src/records/`、`src/studies/` | 表单、记录修订和复核会话 |
| `src/analysis/`、`src/tools/`、`src/citation/`、`src/figure/` | 统计、工具目录、报告清单与图表 |
| `src/external/`、`external-tools/` | 导入服务和可选的 Python、R 工具 |
| `src/adapters/`、`adapters/` | 宿主授权、文件操作与内嵌说明 |
| `src/bin/`、`src/install/` | 窗口程序、独立适配器、安装事务 |
| `xtask/`、`.github/` | 可复现检查、浏览器测试与 CI 编排 |
| `docs/manifest.yaml`、`feature_manifest.json` | 文档索引和历史能力清单 |

Rust 单测靠近所属模块。跨入口测试使用临时工作区和合成资料。运行时数据库、凭据、程序产物和脚本环境应置于源文件集合之外。
