# Windows 桌面版、Web 与 OpenTUI

[安装详情](INSTALL.md) · [文献入门](getting-started.md) · [常用命令](../examples/README.md)

## 选择入口

| 使用方式 | 启动 | 退出 |
| --- | --- | --- |
| Windows 桌面版 | 完整解压 ZIP，打开 `SuperMedicineInstaller.exe`，选独立目录安装，再打开目标目录里的 `SuperMedicineGUI.exe` | 关闭窗口，受管的本机服务随之停止 |
| Python 桌面版 | 安装 `.[desktop]` 后运行 `supermedicine-gui` | 关闭窗口 |
| 本机浏览器 | 运行 `supermedicine web`，访问 <http://127.0.0.1:8000> | 在启动服务的终端按 Ctrl+C |
| OpenTUI | 安装 Bun，项目目录运行 `npm ci` 和 `supermedicine tui` | 输入框外按 Q |

Windows 命令行可用安装目录下的 `.\dist\SuperMedicine.exe` 代替 `supermedicine`。若端口冲突，运行 `supermedicine web --port 8765`，再打开相应地址。

## 第一次使用

1. 在「工作区」创建项目，在「论文」导入一份能选中文字的 PDF。导入的是副本，原文件不变。
2. 查看索引结果。`ocr_required` 表示需要先识别文字；`imported_with_index_error` 表示已保存副本但索引失败。修正原因后可重新导入。
3. 在「设置」的 LLM 区域填写服务商、接口格式、地址、模型和密钥环境变量名，再切换到该模型。环境变量须在启动前设置；直接输入密钥会把它写入本地配置。
4. 在「对话」选择同一工作区，输入“仅依据当前工作区证据，概括研究对象，列出文献标题与页码”。打开对应页面复核。若提示证据不足，先查选中的工作区与索引，再调整问题。

同名服务商、同一地址可只修改部分参数；换地址要重新填写模型和密钥来源。超时必须大于 0，生成长度为正整数。温度范围 0–2（Anthropic 为 0–1），Top P 范围为 (0, 1]。中断或超长的回答不能当作完整结果。

## 预览分析命令

在「工具」中扫描 Python 或 R 工具，导入工作区后点「检查」。输入工作区相对路径，指定分析方法与列名，或填写 UMAP 维数、邻居数和随机种子。留空输入时，内置脚本使用示例数据。**检查不会运行脚本**，也不能证明数据列、行数或依赖满足要求。需要实际计算时，先审阅脚本，再按工具目录里的 README 操作。

## 终端快捷操作

用 Tab 移动焦点，Enter 确认，Esc 取消或返回导航，PgUp / PgDn 滚动。输入框内不要粘贴密钥。

| 页面 | 输入 |
| --- | --- |
| 模型 | 已有名称可切换；新增示例：`add:demo https://api.example.com/v1 model DEMO_API_KEY timeout=60 max_tokens=2048`，先替换示例值 |
| 论文 | `search:关键词` 或 `search:crossref:关键词`，选中候选项再导入 |
| 工具 | `python` 或 `r` 扫描；`add:python/heatmap` 导入；`check:python/heatmap` 只检查 |
| 权限 | `multi:on` 或 `multi:off` 切换四角色工作流 |

在已导入工具的工作区，可在工具 ID 后加一个 JSON 对象，例如 `check:python/python-data-analysis {"tool_kind":"kmeans","columns":"x1,x2","clusters":3}`。路径用 `input_path` 和 `output_path`，UMAP 参数用 `n_neighbors`、`n_components` 和 `seed`。KMeans 默认分两组，Web 的「聚类数」和 CLI 的 `--clusters` 均可设为 2–256，且不能超过不同完整观测的数量。

## 数据、更新与移除

- 工作区位于 `workspaces/<id>`。`SM_PROJECT_ROOT` 指定项目根目录；`SM_CONFIG` 指向配置文件，配置相关状态跟随该文件。换设备前备份工作区、`.supermedicine` 及外置配置目录。
- 关闭程序，用新版安装器选择原安装目录即可更新。默认目录为 `%LOCALAPPDATA%\SuperMedicine`。不要选解压目录。
- 无 Python 时，从原解压目录运行 `.\SuperMedicineInstaller.exe --uninstall-dir "D:\你的安装目录"` 并确认。普通卸载保留工作区和配置。源码安装可先运行 `python uninstall_entry.py --dry-run` 预览。

## 连接与诊断

在「诊断」检查配置、模型和安装；命令行可用 `supermedicine diagnose` 和 `supermedicine log location`。连接中断时先确认服务仍在运行，重连后再提交未完成的问题。

默认使用本机回环地址。非回环监听必须提供 `--auth-token-file`，不要在 URL 中传递令牌。浏览器把访问令牌保存在当前标签页的 `sessionStorage`。远程访问还需 HTTPS 和访问控制；不要在远程监听时使用开发重载。远程模型可能收到文献片段，导入前确认数据授权。
