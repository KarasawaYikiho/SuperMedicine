# Changelog

Source version **Beta0.6.0**.

## [Beta0.6.0]

### 阅读与分析

- **论文阅读器**　左栏显示原文，右栏保留对话。选中段落后可围绕选文提问，点击回答中的引用可回到原页。扫描件请先识别文字。
- **研究记录**　按类别或关键词筛选实验记录模板。两版都支持 JSON 导入导出，原生版还可将记录存入工作区、搜索历史记录并检查编辑冲突。
- **统计分析**　修正生存分析的删失风险集、Log-rank 概率和 Cox 估计。请用原始数据复算旧版相关结果。
- **工作区**　切换项目时，草稿和延迟返回的回答跟随原项目。更新安装失败时，安装器可恢复原有程序文件。

### Windows 版本选择

核对 `SuperMedicine.Beta0.6.0.zip` 与同名 `.sha256` 文件后完整解压。两个桌面入口都需要 Microsoft Edge WebView2。

| 用途 | 入口 |
| --- | --- |
| 直接使用原生工作台 | 打开 `SuperMedicineNative.exe` |
| 继续使用 Python 工作区 | 运行 `SuperMedicineInstaller.exe`，再打开安装目录中的 `SuperMedicineGUI.exe` |
| 使用兼容版命令行 | 运行 `dist/SuperMedicine.exe` |

两版分别存储数据。迁移前请先备份，按[文献库迁移指南](docs/guides/INSTALL.md#native)导入论文。密钥、对话和检查点留在原工作区。

[中文指南](docs/guides/WEB.md) · [English guide](README.md) · [MITNC-1.0](LICENSE) · [第三方许可](THIRD_PARTY_NOTICES.md)

## [v0.6.0] - 2027-01-01

This historical tag introduced the portable Rust workbench, the two-pane paper reader and the revised Windows distribution. The Beta series uses the naming convention in the [release guide](docs/architecture/release-architecture.md).

## [Beta0.5.0] - 2026-07-26

- Added the Chinese desktop and Web workspaces, tool and record views, progress reporting and a packaged GUI self-test.
- Replaced Textual with OpenTUI 0.4.3 and an authenticated NDJSON bridge. Expanded mouse, focus and scrolling tests.
- Required Harness and RAG for research tasks. Added PDF indexing, BM25 evidence, health checks and traceable retrieval decisions. Single-agent operation became the default.

## [Beta0.4.2] - 2026-06-07

Bundled the Bun bridge, OpenTUI 0.4.1, keyboard navigation, the npm lockfile and dependency notices with Python `0.4.2b0`.

## [Beta0.4.1] - 2026-05-31

Unified interactive setup and the Windows installer layout. Added generation previews, log following and redacted diagnostics. Python `0.4.1b0`.

## [Beta0.3.6] - 2026-05-29

Added custom providers, API format detection and overrides, token usage on the dashboard and a dark terminal theme. Python `0.3.6b0`.

## [Beta0.3.5] - 2026-05-29

Added a Chinese Textual interface and optional R/rpy2 survival analysis with missing-dependency reports. Documented CLI paths and adapters. Python `0.3.5b0`.

## [0.1.0-beta] - 2026-05-22

Connected CLI permissions, plugins, checkpoints, OpenCode and local Claude Code. Added citation formatting, reporting checklists, statistics prototypes, bilingual TF-IDF search, monitoring, environment overrides and CI. Fixed empty indexes, plugin exports and installer references.

## [0.1.0-alpha] - 2026-05-22

Introduced sessions, policies, events, configuration, agent orchestration, plugin interfaces, the CLI and the installation manifest with the first regression tests.
