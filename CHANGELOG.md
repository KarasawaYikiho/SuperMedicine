# Changelog

Current release **v0.6.0**.

## [v0.6.0] - 2027-01-01

### Windows 快速开始

下载 `SuperMedicine.v0.6.0.zip` 和同名的 `.sha256` 校验文件。核对 SHA-256 后完整解压。

- **Rust 原生版**　双击 `SuperMedicineNative.exe` 即可打开工作台，桌面界面使用 Microsoft Edge WebView2。
- **Python 兼容版**　运行 `SuperMedicineInstaller.exe` 安装，在目标目录打开 `SuperMedicineGUI.exe`。命令行入口为 `dist/SuperMedicine.exe`。
- 两版的工作区独立存储。已有项目请先备份，再按[文献库迁移指南](docs/guides/INSTALL.md#native)导入。模型密钥、历史对话和检查点保留在原工作区。

### 本次更新

- **双栏论文阅读器**　左侧按页查看、搜索原文，右侧围绕全文或选文连续提问。点击引用可回到对应页。扫描件需先识别文字。
- **实验记录**　按类别和关键词查找肿瘤研究模板。两版均支持 JSON 导入导出，原生版增加工作区归档、检索和版本冲突检查。
- **统计分析**　修正生存分析中的删失风险集、Log-rank 概率和 Cox 估计。使用旧版结果前请重新核算。
- **研究工作区**　更新桌面、Web、终端和安装界面，改进文献索引、模型配置与引用核验，修复切换工作区后草稿和延迟回复错位的问题。
- **安装与恢复**　升级时保留配置和用户数据。脚本更新写入安装记录失败时，恢复原程序文件。

[中文使用指南](docs/guides/WEB.md) · [English guide](README.md) · [MITNC-1.0](LICENSE) · [第三方许可](THIRD_PARTY_NOTICES.md)

## [Beta0.5.0] - 2026-07-26

- Moved terminal interaction to OpenTUI 0.4.3 with an authenticated NDJSON bridge. Removed the Textual renderer. Added mouse, focus and scroll coverage.
- Shipped the desktop GUI, Chinese interface, Web workspace, tool and experiment routes, progress reporting and frozen GUI self-check.
- Made Harness and RAG required. Added lifecycle IDs, workspace PDF indexing, traceable BM25 context, explicit skip reasons and shared health checks.
- Defaulted to single-agent operation; optional collaboration uses the same permission and audit checks.

## [Beta0.4.2] - 2026-06-07

Packaged the Bun/OpenTUI 0.4.1 bridge, navigation shortcuts, lockfile and third-party notices. Python version: `0.4.2b0`.

## [Beta0.4.1] - 2026-05-31

Aligned interactive setup, standalone installer and application EXE layouts. Documented permission modes, preview-first generation, log location and follow behavior. Added checks for diagnostic redaction and workspace visibility. Python version: `0.4.1b0`.

## [Beta0.3.6] - 2026-05-29

Allowed custom providers, inferred API formats and explicit overrides. Added dashboard token usage and a dark terminal theme. Python version: `0.3.6b0`.

## [Beta0.3.5] - 2026-05-29

Added optional R/rpy2 survival analysis with explicit missing-dependency results, a Chinese Textual UI, CLI path guidance and adapter documentation. Python version: `0.3.5b0`.

## [0.1.0-beta] - 2026-05-22

Connected permissions, plugins, agent checkpoints, OpenCode and local Claude Code invocation to the standalone CLI. Added reporting checklists, citation formatting, statistics prototypes, bilingual TF-IDF retrieval, monitoring, environment overrides and CI. Fixed empty-index storage, plugin exports and installer references.

## [0.1.0-alpha] - 2026-05-22

Introduced the kernel, configuration, events, sessions, policies, agent orchestration, plugin interfaces, CLI, installation manifest and initial tests.
