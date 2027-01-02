# 安装、迁移和卸载

SuperMedicine **Beta0.7.0**.

[操作指南](WEB.md) · [First workspace](getting-started.md) · [排查启动问题](#troubleshooting)

<a id="verify"></a>
## 核对下载文件

在同一 [Release](https://github.com/KarasawaYikiho/SuperMedicine/releases) 页面下载 Windows x64 应用 ZIP 和文件名末尾带 `.sha256` 的校验文件。文件名中的版本必须相同。GitHub 自动生成的 Source code 归档用于从源码构建。

在下载目录打开 PowerShell，运行以下命令并输入 ZIP 文件名。每次解压请选择新的目标目录。

```powershell
$zip = Read-Host "ZIP filename"
$expected = ((Get-Content -LiteralPath "$zip.sha256" -Raw).Trim() -split '\s+')[0]
$actual = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
if ($actual -ne $expected) { throw "Checksum mismatch" }
Expand-Archive -LiteralPath $zip -DestinationPath .\SuperMedicineDownload
```

## 直接使用或安装到固定位置

打开解压后的版本目录。双击 `SuperMedicineGUI.exe` 可启动桌面工作台，系统需有 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。命令行使用 `SuperMedicine.exe`。旧快捷方式可继续指向内容相同的 `SuperMedicineNative.exe`。

需要固定安装位置时，运行 `SuperMedicineInstaller.exe`，选择与解压目录分开的空文件夹。安装器会写入命令行程序、桌面程序和安装记录。适配器、导入工具示例和文档仍在解压目录中。

```powershell
.\SuperMedicine.exe --version
.\SuperMedicine.exe test
.\SuperMedicine.exe web --port 8000
```

浏览器打开 <http://127.0.0.1:8000>，按 Ctrl+C 停止服务。要使用终端界面，运行 `.\SuperMedicine.exe tui`。

<a id="https"></a>
## 从其他设备访问

在可信网络内，先选定服务所在计算机的 IP 和数据目录。持有访问密钥的人可以读写、导出或删除该目录内的所有工作区，并调用已配置的模型。需要隔离资料时，为不同使用者分别指定 `--data-dir`、端口和密钥。

1. 准备客户端信任的 PEM 证书链，首张证书的 IP SAN 应包含监听地址。另存与它匹配的未加密 PEM 私钥。
2. 用密码管理器生成随机访问密钥，例如 64 个随机十六进制字符，单行保存为 UTF-8 无 BOM 文件。密钥和私钥放在仅服务账户可读的本机目录，使用普通文件。
3. 将下面的示例地址、目录和文件名换成实际值。按需在防火墙中限制可连接的设备。

```powershell
.\SuperMedicine.exe --data-dir D:\Research\Shared web --host 192.0.2.10 --port 8443 --auth-token-file D:\Keys\access.txt --tls-cert D:\Keys\chain.pem --tls-key D:\Keys\server.key
```

在另一台设备打开终端显示的 HTTPS 地址，核对证书后[登录工作台](WEB.md#login)。无法连接时，检查地址、证书和防火墙。服务只绑定单个具体 IP。要轮换访问密钥，按 Ctrl+C 停止服务，替换文件后重新启动。

<a id="backup"></a>
## 备份、换机与更新

关闭桌面、终端和 Web 服务。旧 Python 版用户请保留原目录，另选空目录安装，再按[旧项目迁移步骤](#native)导入资料。

原生版正常启动时依次采用 `--data-dir`、`SM_DATA_DIR` 和系统默认目录。Windows 默认目录通常为 `%LOCALAPPDATA%\SuperMedicine\SuperMedicine\data\native`，其中应有 `library.sqlite3` 和 `research.sqlite3`。

从新解压目录运行下列命令。`diagnose data`、`backup create` 和 `backup restore` 均须明确传入 `--data-dir`。首次核对原目录时请用 `diagnose data`，它不会补建缺失的数据库。`init` 则会初始化目录。

### 在原设备创建备份

备份包含全部工作区和共享记录。请确认接收方有权查看全部内容。将路径换成实际值，先建好私有父目录 `D:\Backup`，备份使用一个新目录。检查两库的 `inspection` 均为 `checked`，并核对工作区、论文、笔记和问答数量。若数量为零，先与原设备记录比对。

```powershell
.\SuperMedicine.exe diagnose data --data-dir D:\Research\Current
.\SuperMedicine.exe backup create D:\Backup\Review --data-dir D:\Research\Current --confirm
```

在另一处保存命令返回的 `manifest_sha256`。将备份目录中的 `library.sqlite3`、`research.sqlite3` 和 `manifest.json` 一起复制到新设备。备份包含论文原件、笔记、对话存档和已导入的工具快照。资料正文和脚本中自行填写的信息会原样保留，请妥善保管。

### 在新设备核验和恢复

使用原设备记录的摘要。目标目录须尚不存在，父目录须已存在。每条命令成功后再继续。

```powershell
$digest = Read-Host "原设备的 manifest_sha256"
.\SuperMedicine.exe backup verify D:\Backup\Review --sha256 $digest
.\SuperMedicine.exe backup restore D:\Backup\Review --data-dir D:\Research\Restored --sha256 $digest --confirm
.\SuperMedicine.exe diagnose data --data-dir D:\Research\Restored
```

核对两库数量后，用 `.\SuperMedicine.exe --data-dir D:\Research\Restored web` 打开新目录，抽查原文、笔记和引用位置。确认后再调整启动参数或 `SM_DATA_DIR`。恢复不会切换当前目录。

模型密钥需要重填，目录权限恢复为沙箱模式。另行核对外部配置、策略文件、工具源目录、解释器和依赖，再按需授权。

单库超过 256 MiB、存在 SQLite 日志或目录仍在使用时，保留完整原目录和所有旁路文件。先确认程序正常退出，再检查。更新本机版本前也请备份。便携版从新的解压目录启动，已安装版本用新安装器选择现有安装位置并确认更新。

<a id="model-keys"></a>
## 保存模型密钥

Windows 使用当前用户的 DPAPI。Linux 和 macOS 先在数据目录之外创建独立密钥文件。以下命令只在首次配置时创建文件。

```sh
mkdir -p "$HOME/.supermedicine-keys"
chmod 700 "$HOME/.supermedicine-keys"
supermedicine llm create-key-file "$HOME/.supermedicine-keys/model.key"
export SM_MODEL_KEY_FILE="$HOME/.supermedicine-keys/model.key"
supermedicine diagnose config
```

以后每次启动前，将 `SM_MODEL_KEY_FILE` 指向同一文件的绝对路径。该文件须由当前用户拥有，权限为 `0400` 或 `0600`，路径中不得使用符号链接。请与数据库分开保管。文件缺失或错误时，已保存的密钥会锁定。无密钥的本机模型和临时环境配置仍可使用。

Linux 和 macOS 从旧版升级后，先备份，再运行 `supermedicine llm protect-legacy-keys` 加密可识别的旧明文密钥。用 `supermedicine llm list` 检查每个服务。若 `key_locked` 仍为 `true`，核对密钥文件，或在模型设置中重新填写密钥。

<a id="native"></a>
## 从旧项目迁入

旧版项目目录和新安装目录分开放置。如果原文件是 `D:\Research\Old\workspaces\review\workspace.yaml`，传入旧项目根目录和原工作区 ID。新库中该 ID 必须尚未使用。

```powershell
.\SuperMedicine.exe -w review workspace migrate "D:\Research\Old"
.\SuperMedicine.exe -w review paper list
.\SuperMedicine.exe -w review experience list
.\SuperMedicine.exe -w review history
```

迁移会核对原件和元数据，重建检索索引，并读取已确认的私有笔记与会话历史摘要。原件不匹配、记录损坏或导入途中来源发生变化时，本次导入回滚。核对记录数、页码和一个已知检索词后再开始编辑。

通用笔记对所有工作区可见。先审阅旧版通用笔记的 `confirmed.jsonl`，再单独导入该文件。

```powershell
.\SuperMedicine.exe workspace migrate-general "D:\Backup\confirmed.jsonl" --confirm
```

请在新工作台重新选择模型、授权目录和导入可信工具。旧检查点与完整会话保留在原项目中。导入是一次性复制。

### 检查旧版资料库

退出旧版程序。若要检查旧项目的 `data.db`，可指定项目根目录、配置目录或文件本身。只需查看结构和记录数时，运行第一条命令。需要保存原始副本时，先准备好私有备份目录，再运行第二条。

```powershell
.\SuperMedicine.exe workspace inspect-legacy-db "D:\Research\Old"
.\SuperMedicine.exe workspace inspect-legacy-db "D:\Research\Old" --backup "D:\Backup\legacy.db" --confirm
```

`checked` 为 `true` 表示已核对 SQLite 完整性和旧版四表或五表结构。`users_table_present` 为 `false` 时，库中没有用户表，`counts` 里也没有 `users`。为 `true` 且 `counts.users` 为 `0` 时，用户表存在且为空。`null` 表示未完成核对。

备份会核对原件与副本的 SHA-256，拒绝覆盖已有文件。副本可能包含账号资料和会话正文，请保存在受限目录中。

文件超过 64 MiB、疑似截断或损坏时，按原样保留的副本标为 `raw_unverified`。如发现 SQLite 日志文件，先用旧版程序正常关闭资料库，保留所有旁路文件。检查和备份不会向新工作区导入账号或会话。

## 从源码运行

准备 [rustup](https://rustup.rs/)、Git 和本机 C/C++ 链接工具。Windows 采用 MSVC x64，使用 Visual Studio 的 C++ 桌面开发组件和 Windows SDK。首次运行会按 `rust-toolchain.toml` 获取 Rust 及 `wasm32-unknown-unknown`，Cargo 按锁文件解析依赖。

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
cargo run --locked -- web
```

用 `cargo run --locked -- tui` 打开终端界面。Windows 可运行 `cargo run --locked -- desktop`。Linux 和 macOS 使用 Web、CLI 或 TUI。内置分析、文献库与网页都随程序提供。需要外部工具时再配置相应解释器。

## 卸载

退出程序，再从解压目录运行安装器。选中原安装目录，选择卸载并核对确认内容。安装器按安装记录核对文件，保留数据目录和个人文件。若程序文件已被其他程序修改，先核对其来源。

便携用户可直接移除解压目录。停用设备前单独检查数据目录、WebView2 缓存、导出文件、备份和已保存凭据。

<a id="troubleshooting"></a>
## 常见启动问题

| 现象 | 处理 |
| --- | --- |
| 校验值不一致 | 重新下载同一版本的 ZIP 和校验值。 |
| 桌面窗口无法打开 | 检查 WebView2，用 `supermedicine test` 检查本地服务，也可先使用 Web 入口。 |
| 端口已占用 | 运行 `supermedicine web --port 0`，使用终端打印的地址。 |
| 新版本工作区为空 | 检查 `SM_DATA_DIR` 和启动参数，用 `diagnose data --data-dir 目录` 核对原目录。 |
| PDF 提示需要 OCR | 用「原版」查看扫描页。需要检索或问答时，在本机生成带文字层的副本并重新导入。 |
| 安装器拒绝更新 | 检查选中的目录和安装记录。旧 Python 安装请保留原目录，另选空目录并按迁移步骤处理。 |
