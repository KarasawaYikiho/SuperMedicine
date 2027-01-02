mod archives;
mod backup;
mod collections;
#[path = "../shared/credential_input.rs"]
mod credential_input;
mod external;
mod figure;
mod harness;
mod help;
mod logs;
mod ollama;
mod output;
mod studies;
mod tools;
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    io::{self, IsTerminal, Read, Write},
    path::PathBuf,
};
use supermedicine::{
    analysis::{Analysis, numeric_json::MeasurementJson, parameters},
    app::{App, ConfigKey, Error, Result, source_options},
    artifacts, citation, desktop, install,
    journal::{self, NoteEdit, NoteExport, NoteFormat, Scope},
    library::{Library, Metadata},
    online,
    research::{Answer, ProviderEdit},
    terminal, tools as native, web,
};

#[derive(Parser)]
#[command(
    name = "supermedicine",
    version,
    about = "SuperMedicine · 文献、证据复核与统计"
)]
struct Cli {
    /// 数据目录，优先于 SM_DATA_DIR
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// 目标工作区 ID
    #[arg(long, short = 'w', global = true)]
    workspace: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

fn config_key_help() -> String {
    format!(
        "用 diagnose config --key rag-top-k 查询单项来源。忽略大小写和可选前缀 SM_，连字符与下划线等价。\n支持 {}。\napplied 表示该变量是否生效。只有检索和任务限制显示生效数值。",
        ConfigKey::names().collect::<Vec<_>>().join("、")
    )
}

#[derive(Subcommand)]
enum Command {
    /// 显示项目许可证 MITNC-1.0 或第三方许可
    License {
        /// 显示原生版依赖的许可与署名
        #[arg(long)]
        third_party: bool,
    },
    /// 查看版本、工作区及模型状态
    Status {
        /// 输出完整 JSON。重定向或管道默认使用此格式
        #[arg(short, long, visible_alias = "json")]
        verbose: bool,
    },
    /// 检查本地资源和配置，不调用模型
    Diagnose {
        /// config 显示配置来源。data 在启动前只读检查 --data-dir 指定的两份数据库
        #[arg(default_value = "all", value_parser = ["all", "config", "install", "llm", "data"])]
        topic: String,
        /// 仅用于 config。查询一个配置来源，例如 --key rag-top-k
        #[arg(long, value_name = "KEY", long_help = config_key_help())]
        key: Option<ConfigKey>,
    },
    /// 离线备份、验证或恢复全部工作区的两份原生数据库
    #[command(subcommand)]
    Backup(backup::Commands),
    /// 用独立临时数据检查内置文献库、工具和审计服务
    Test,
    /// 初始化原生数据目录，检查现有数据库
    Init {
        /// 将本次进程中的 SM_LLM_* 配置另存为新模型服务并选中
        #[arg(long)]
        import_llm_env: bool,
    },
    /// 查看设置和日志容量
    #[command(subcommand)]
    Settings(Settings),
    /// 查看权限和模板边界
    Sandbox,
    /// 启动 Web 工作台。默认绑定本机，跨设备访问须配置 HTTPS 和访问密钥
    Web {
        /// 监听一个具体的本机 IP 地址
        #[arg(long, default_value = "127.0.0.1")]
        host: std::net::IpAddr,
        /// 监听端口
        #[arg(long, default_value_t = 8000)]
        port: u16,
        /// 单行 Bearer 访问密钥文件
        #[arg(long, requires_all = ["tls_cert", "tls_key"], conflicts_with = "allow_shutdown")]
        auth_token_file: Option<PathBuf>,
        /// PEM 证书链，首张证书对应本机 IP
        #[arg(long, requires = "auth_token_file")]
        tls_cert: Option<PathBuf>,
        /// 与首张证书匹配的未加密 PEM 私钥文件
        #[arg(long, requires = "auth_token_file")]
        tls_key: Option<PathBuf>,
        /// 允许同机管理程序通过本地 API 正常关闭此服务
        #[arg(long)]
        allow_shutdown: bool,
    },
    /// 在 Windows 原生窗口打开工作台
    Desktop,
    /// 进入终端工作台
    Tui {
        /// 仅输出运行环境和应用状态，不进入终端工作台
        #[arg(long)]
        dry_run: bool,
    },
    /// 管理独立文献库
    #[command(subcommand)]
    Workspace(Workspaces),
    /// 导入、编辑、检索和回看原文
    #[command(subcommand)]
    Paper(Papers),
    /// 保存、复核和导出当前工作区的本地证据集
    #[command(subcommand, visible_alias = "rag-context")]
    Collection(collections::Commands),
    /// 只根据当前工作区文献回答问题
    #[command(alias = "ask")]
    Run {
        /// 要根据工作区文献回答的问题
        task: String,
        /// 输出完整回答、来源、用量和复核信息。重定向或管道默认使用此格式
        #[arg(long)]
        json: bool,
        /// 允许本次将问题和证据发送给当前远程模型
        #[arg(long)]
        allow_remote: bool,
        /// 本次使用单角色问答或四角色复核，省略时沿用当前设置
        #[arg(long, value_enum)]
        agents: Option<Agents>,
        /// 从匹配的检查点继续未完成的任务
        #[arg(long)]
        resume: bool,
    },
    /// 查看问答活动或恢复记录
    History {
        /// 列出最近 100 次任务及其 ID
        #[arg(long, conflicts_with = "monitor")]
        runs: bool,
        /// 查看任务进度、耗时和权限审计摘要
        #[arg(long)]
        monitor: bool,
    },
    /// 查找、查看和导出当前工作区保存的对话
    #[command(subcommand)]
    Archive(archives::Commands),
    /// 核验独立任务或离线汇总用户提供的 JSONL 记录
    #[command(subcommand)]
    Harness(harness::Commands),
    /// 管理经过复核的笔记
    #[command(subcommand)]
    Experience(Notes),
    /// 管理实验记录与结果档案
    #[command(subcommand)]
    ExperimentRecord(Records),
    /// 保存记录草稿、关联文献并复核归档
    #[command(subcommand)]
    Experiment(studies::Commands),
    /// 管理模型。密钥只从标准输入接收
    #[command(subcommand)]
    Llm(Models),
    /// 查看和切换四角色复核
    #[command(subcommand)]
    MultiAgent(Switch),
    /// 查找本机工具，查看、预检或执行内置工具
    #[command(subcommand)]
    Tool(Tools),
    /// 导入和管理用户提供的 Python 与 R 工具
    #[command(subcommand)]
    External(external::Commands),
    /// 查看或调用独立模式、OpenCode 和 Claude Code 的适配器
    Adapter(supermedicine::adapters::Options),
    /// 预览、复核和管理工作说明与静态模板，不执行脚本
    #[command(subcommand, alias = "self-evolution")]
    SelfEvolve(Artifacts),
    /// 查看本机服务权限范围
    #[command(subcommand)]
    Permission(Permissions),
    /// 从标准输入读取带 action 的统计 JSON
    Analyze,
    /// 从标准输入读取引用或写作规范参数
    Standard {
        /// 规范名称，例如 standard.citation.ama 或 standard.prisma
        action: String,
    },
    /// 从标准输入读取绘图数据，输出图表和质量检查结果
    Figure {
        /// 绘图操作名称
        #[arg(default_value = "figure.workflow")]
        action: String,
        /// 只读导入一个本地图表、CSV/TSV 数据表或已保存的图表规格
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// 管理应用日志
    #[command(subcommand)]
    Log(logs::Commands),
    /// 安装或更新当前原生程序
    Install {
        /// 安装目录
        target: PathBuf,
        /// 仅预览安装或更新计划
        #[arg(long)]
        dry_run: bool,
    },
    /// 只移除已登记的程序，保留工作区
    Uninstall {
        /// 已登记的安装目录
        target: PathBuf,
        /// 确认移除已登记的程序文件
        #[arg(long)]
        confirm: bool,
        /// 仅预览卸载计划
        #[arg(long)]
        dry_run: bool,
    },
}
#[derive(ValueEnum, Clone, Copy)]
enum Agents {
    Single,
    Multi,
}
#[derive(Subcommand)]
enum Permissions {
    /// 查看路径策略及其适用范围
    Status,
    /// 列出明确授权的外部目录
    Roots,
    /// 设置 sandbox、conservative 或 full，完全访问必须明确确认
    Mode {
        /// 要启用的路径访问模式
        mode: String,
        /// 确认启用完全访问模式
        #[arg(long)]
        confirm_full: bool,
        /// 保留非交互调用形式，本命令始终需要显式确认
        #[arg(long)]
        no_interactive: bool,
    },
    /// 授权本机绝对目录，在保守模式下生效
    Authorize {
        /// 要授权的绝对目录路径
        path: String,
        /// 仅生成五分钟内有效的网页确认码
        #[arg(long)]
        prepare: bool,
    },
    /// 撤销目录授权和未使用的确认码
    Revoke {
        /// 已授权的目录路径
        path: String,
    },
    /// 检查策略和路径安全性，不执行请求的操作。相对路径以数据目录为准
    Check {
        /// 要检查的路径
        path: String,
        /// 拟执行的操作，可选 read、write、delete 或 execute
        #[arg(long, default_value = "read")]
        operation: String,
    },
    /// 依照当前策略核对普通文件的字节数，不读取内容
    Inspect {
        /// 要核对大小的文件路径
        path: String,
    },
}
#[derive(Subcommand)]
enum Settings {
    /// 查看当前应用设置
    Show,
    /// 查看或调整日志容量上限
    LogLimit {
        /// 新的字节上限，调低后会清理超额旧日志
        bytes: Option<i64>,
    },
}
#[derive(Subcommand)]
enum Artifacts {
    /// 列出工作说明和模板
    List,
    /// 查看工作说明、复核计划与模板内容
    Show {
        /// 工作说明 ID
        id: String,
    },
    /// 根据工作要求生成待复核的说明和模板预览
    Generate {
        /// 需要完成的工作及复核要求
        instruction: String,
        /// 模板类型，可选 markdown、python_tool 或 r_tool
        #[arg(long, default_value = "markdown")]
        kind: String,
    },
    /// 确认已复核的预览
    Confirm {
        /// 待确认的预览 ID
        id: String,
    },
    /// 删除指定工作说明及其模板
    Delete {
        /// 工作说明 ID
        id: String,
        /// 重复工作说明 ID 以确认删除
        #[arg(long)]
        confirm: String,
    },
}
#[derive(Subcommand)]
enum Tools {
    /// 默认列出 Rust 工具。指定目录后只读发现 Python 与 R 工具
    Scan(tools::Scan),
    /// 查看当前工作区可用和已启用的内置工具数量
    Init,
    /// 默认列出已启用的 Rust 工具。可按语言查看已导入的脚本
    List(tools::List),
    /// 查看已添加的 Rust 工具设置，包括已停用项
    State {
        /// 只查看指定的内置工具 ID
        id: Option<String>,
    },
    /// 修改当前工作区内置工具状态，两个开关都须明确指定
    Configure {
        /// 要配置的内置工具 ID
        id: String,
        /// 上次查看工具状态时返回的 revision
        #[arg(long)]
        expected_revision: String,
        /// 是否启用此工具
        #[arg(long, action=clap::ArgAction::Set,required=true)]
        enabled: bool,
        /// 是否仅允许预检
        #[arg(long, action=clap::ArgAction::Set,required=true)]
        preview_only: bool,
    },
    /// 按时间倒序查看内置工具状态变更，不包含调用参数
    History {
        /// 只查看指定内置工具的变更
        #[arg(long)]
        id: Option<String>,
        /// 最多返回的变更条数，范围 1–512
        #[arg(long,default_value_t=50,value_parser=clap::value_parser!(u16).range(1..=512))]
        limit: u16,
    },
    /// 在当前工作区启用一个或多个内置工具
    Add {
        /// 工具 ID，可带 rust/ 前缀
        #[arg(required = true)]
        selections: Vec<String>,
    },
    /// 查看已启用工具的参数和设置
    Show {
        /// 内置工具 ID
        id: String,
    },
    /// 从标准输入读取参数 JSON。只预检，不计算
    Prepare {
        /// 内置工具 ID
        id: String,
    },
    /// 仅执行已在当前工作区启用的原生动作
    Run {
        /// 内置工具 ID
        id: String,
        /// 仅检查标准输入中的参数 JSON，不执行计算
        #[arg(long)]
        dry_run: bool,
    },
}
#[derive(Subcommand)]
enum Workspaces {
    /// 用 --workspace 指定的 ID 创建工作区
    Init {
        /// 工作区显示名称
        #[arg(long)]
        name: Option<String>,
    },
    /// 列出本机工作区
    List,
    /// 查看 --workspace 指定的工作区
    Show,
    /// 删除指定工作区及其记录
    Delete {
        /// 重复工作区 ID 以确认删除
        #[arg(long)]
        confirm: String,
    },
    /// 从旧项目导入文献、私有笔记和对话摘要，保留原目录
    Migrate {
        /// 旧项目的根目录
        project: PathBuf,
    },
    /// 只读检查旧版 data.db 的结构与记录数，不导入账号、会话或模型状态
    ///
    /// 先关闭旧版程序。识别四表和五表结构，users_table_present 表示是否有用户表。
    /// 完整检查限 64 MiB。超限、截断或损坏时可保留原始副本。
    /// 发现 SQLite 旁路日志时不复制。
    InspectLegacyDb {
        /// 旧项目目录、旧配置所在目录或指定的旧库文件
        source: PathBuf,
        /// 原样备份到新文件，可能包含个人资料及会话正文
        #[arg(long, requires = "confirm", value_name = "NEW_FILE")]
        backup: Option<PathBuf>,
        /// 确认将完整原始资料写入指定的私有位置
        #[arg(long, requires = "backup")]
        confirm: bool,
    },
    /// 单独导入旧版通用笔记，所有工作区均可查看
    MigrateGeneral {
        /// 旧版通用笔记的 JSONL 文件
        #[arg(value_name = "confirmed.jsonl")]
        file: PathBuf,
        /// 确认这些笔记可由所有工作区查看
        #[arg(long, required = true)]
        confirm: bool,
    },
}
#[derive(Subcommand)]
enum Papers {
    /// 将本地文献导入当前工作区
    Import {
        /// 要导入的文献文件
        file: PathBuf,
        /// 为文献指定标题
        #[arg(long)]
        title: Option<String>,
    },
    /// 列出当前工作区的文献
    List,
    /// 查看文献详情和元数据
    Show {
        /// 文献 ID
        id: String,
    },
    /// 从标准输入读取要更新的元数据 JSON
    Edit {
        /// 文献 ID
        id: String,
        /// 上次查看时返回的 updated_at
        #[arg(long)]
        updated_at: String,
    },
    /// 从当前工作区删除文献
    Delete {
        /// 文献 ID
        id: String,
        /// 重复文献 ID 以确认删除
        #[arg(long)]
        confirm: String,
    },
    /// 检索当前工作区的文献片段
    Search {
        /// 本地检索词
        query: String,
        /// 最多返回的匹配项数
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// 同时返回本次检索的词项覆盖与段落命中统计
        #[arg(long)]
        diagnostics: bool,
    },
    /// 查看文献指定页的原文
    Page {
        /// 文献 ID
        id: String,
        /// 页码，从 1 开始
        page: u32,
    },
    /// 从文献库导出原文件，不覆盖同名文件
    Export {
        /// 文献 ID
        id: String,
        /// 要写入的新文件路径
        file: PathBuf,
    },
    /// 向 PubMed 或 Crossref 发送检索词
    Online {
        /// 要发送给外部文献服务的检索词
        query: String,
        /// 检索来源，可选 pubmed 或 crossref
        #[arg(long, default_value = "pubmed")]
        source: String,
        /// 最多返回的检索结果数
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// 在线获取题录和可用摘要并导入工作区，不下载全文
    ImportOnline {
        /// 文献来源，可选 pubmed 或 crossref
        source: String,
        /// PubMed 的 PMID 或 Crossref 的 DOI
        external_id: String,
    },
    /// 发送 DOI 或 PMID 到文献服务，补齐空缺字段
    Enrich {
        /// 文献 ID
        id: String,
        /// 同意将标识符发送至外部文献服务
        #[arg(long)]
        confirm_enrich: bool,
        /// 上次查看时返回的 updated_at
        #[arg(long)]
        updated_at: String,
    },
}
#[derive(Subcommand)]
enum Records {
    /// 列出模板及字段
    Templates,
    /// 按标题、模板标识或记录内容检索，每页 40 条
    List {
        /// 要匹配的关键词
        #[arg(long, default_value = "")]
        query: String,
        /// 跳过的匹配记录数
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// 查看完整实验记录和修订号
    Show {
        /// 实验记录 ID
        id: String,
    },
    /// 将可复用的记录 JSON 写入标准输出
    Export {
        /// 实验记录 ID
        id: String,
    },
    /// 从标准输入读取记录 JSON
    Add,
    /// 从标准输入读取完整记录 JSON，指定原修订号
    Edit {
        /// 实验记录 ID
        id: String,
        /// 要更新的记录修订号
        #[arg(long)]
        revision: i64,
    },
    /// 核对修订号后删除实验记录
    Delete {
        /// 实验记录 ID
        id: String,
        /// 上次查看时返回的修订号
        #[arg(long)]
        revision: i64,
        /// 重复记录 ID 以确认删除
        #[arg(long)]
        confirm: String,
    },
}
#[derive(Subcommand)]
enum Notes {
    /// 列出当前工作区中的笔记
    List {
        /// 同时列出所有工作区共享的通用笔记
        #[arg(long)]
        include_general: bool,
        /// 只列出关联原文的工作区笔记
        #[arg(long, conflicts_with = "include_general")]
        linked: bool,
    },
    /// 导出已保存的笔记。默认输出当前工作区的 JSON
    Export {
        /// 导出文件格式
        #[arg(long, value_enum, default_value = "json")]
        format: NoteFormat,
        /// 仅导出此篇笔记
        #[arg(long)]
        id: Option<String>,
        /// 仅当单篇笔记的修订号未变化时才导出
        #[arg(long, requires = "id")]
        revision: Option<u64>,
        /// 同时导出所有工作区共享的通用笔记
        #[arg(long)]
        include_general: bool,
        /// 保存到新文件，不覆盖已有文件
        #[arg(long, visible_alias = "file", short)]
        output: Option<PathBuf>,
    },
    /// 查看笔记内容和修订号
    #[command(alias = "view")]
    Show {
        /// 笔记 ID
        id: String,
    },
    /// 核验工作区摘录，返回论文 ID、页码、页内 UTF-8 起始字节和原文
    Source {
        /// 已保存摘录的笔记 ID
        id: String,
        /// 上次查看这篇笔记时的修订号
        #[arg(long)]
        revision: u64,
    },
    /// 从标准输入读取 title、summary、tags 等 JSON 字段，需要 confirm=true
    ///
    /// 工作区摘录可将 experience source 的完整返回对象作为 source。
    /// 此时 summary 是可选批注，保存时会核验原文并附上论文标题和页码。
    Add,
    /// 从标准输入读取部分字段、scope 和原 revision
    Edit {
        /// 笔记 ID
        id: String,
    },
    /// 删除一篇笔记
    Delete {
        /// 笔记 ID
        id: String,
        /// 重复笔记 ID 以确认删除
        #[arg(long)]
        confirm: String,
        /// 删除所有工作区共享的通用笔记
        #[arg(long)]
        general: bool,
        /// 从最近一次查看的笔记中读取 revision，防止误删新版本
        #[arg(long)]
        revision: u64,
    },
    /// 根据摘要中的关键词推荐标签，不保存笔记
    Suggest {
        /// 待分析的笔记摘要
        summary: String,
    },
}
#[derive(Subcommand)]
enum Switch {
    /// 查看是否已启用四角色复核
    Status,
    /// 默认启用四角色复核
    Enable,
    /// 默认使用单角色问答
    Disable,
}
#[derive(Subcommand)]
enum Models {
    /// 新建模型加密文件。指定数据目录外尚不存在的绝对路径
    #[cfg(unix)]
    CreateKeyFile {
        /// 新密钥文件的绝对路径
        path: PathBuf,
    },
    /// 使用 SM_MODEL_KEY_FILE 保护可识别的旧版明文模型密钥
    #[cfg(unix)]
    ProtectLegacyKeys,
    /// 列出本机 Ollama 已安装模型。省略提供商时只读默认服务
    #[command(name = "models")]
    Installed(ollama::Options),
    /// 查看指定模型服务的配置，不显示密钥
    Show {
        /// 模型服务名称
        provider: String,
    },
    /// 列出模型服务及其选用状态
    List,
    /// 查看当前模型服务和配置状态
    Status,
    /// 添加或更新模型服务，并选为当前服务
    Add {
        /// 用于标识此服务的名称
        provider: String,
        /// 服务端使用的完整模型名
        #[arg(long)]
        model: String,
        /// 模型服务的 API 根地址
        #[arg(long)]
        base_url: String,
        /// 接口格式，可选 openai、responses、openrouter、anthropic 或 ollama
        #[arg(long, default_value = "openai")]
        api_format: String,
        /// 从标准输入读取一行密钥，最多 4096 个可见 ASCII 字符，不含空格
        #[arg(long, conflicts_with = "clear_api_key")]
        key_stdin: bool,
        /// 移除该服务已保存的密钥
        #[arg(long)]
        clear_api_key: bool,
    },
    /// 切换当前使用的模型服务
    Switch {
        /// 要选用的模型服务名称
        provider: String,
    },
    /// 删除已保存的模型服务及其密钥
    Delete {
        /// 要删除的模型服务名称
        provider: String,
        /// 重复模型服务名称以确认删除
        #[arg(long)]
        confirm: String,
    },
}
fn input(max: usize) -> Result<String> {
    let mut raw = String::new();
    io::stdin()
        .take(max as u64 + 1)
        .read_to_string(&mut raw)
        .map_err(|_| Error::Invalid("请用 UTF-8 文本输入。"))?;
    if raw.len() > max {
        return Err(Error::Invalid("输入过长。"));
    }
    Ok(raw)
}
fn parse<T: DeserializeOwned>() -> Result<T> {
    serde_json::from_str(&input(2 * 1024 * 1024)?)
        .map_err(|_| Error::Invalid("请检查 JSON 格式、字段和数据类型。"))
}
fn print_data(data: impl Serialize) -> Result<()> {
    let mut out = output::stdout();
    serde_json::to_writer_pretty(&mut out, &data).map_err(|_| Error::Internal)?;
    writeln!(out).map_err(|_| Error::Internal)
}
fn save_export(file: &std::path::Path, data: &[u8]) -> Result<()> {
    let parent = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| Error::Invalid("无法创建导出文件，请检查目录和写入权限。"))?;
    tmp.write_all(data)
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|_| Error::Internal)?;
    tmp.persist_noclobber(file)
        .map_err(|_| Error::Invalid("导出失败，请选择一个未使用的文件名。"))?;
    Ok(())
}

fn status_summary(status: &Value, terminal: bool, verbose: bool) -> Option<String> {
    if !terminal || verbose {
        return None;
    }
    let health = |name: &str| {
        if status["required_runtime"][name]["healthy"] == true {
            "OK"
        } else {
            "FAIL"
        }
    };
    let model = if status["model"]["configured"] == true {
        "已配置"
    } else {
        "未配置"
    };
    Some(format!(
        "[INFO]CLI_RUNTIME_STATUS: SuperMedicine {} · 工作区 {} · 论文 {} · 模型 {model} · Harness {} · RAG {}",
        env!("CARGO_PKG_VERSION"),
        status["workspace_count"],
        status["paper_count"],
        health("harness"),
        health("rag"),
    ))
}

fn answer_summary(answer: &Answer) -> String {
    let clean = |text: &str| -> String {
        text.chars()
            .filter(|&c| matches!(c, '\n' | '\t') || terminal::printable(c))
            .collect()
    };
    let mut lines = vec![clean(&answer.text)];
    for (i, source) in answer.sources.iter().enumerate() {
        let n = i + 1;
        if answer.citations.contains(&n) {
            let title = clean(&source.title)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(format!("[{n}] {title} · 第 {} 页", source.page));
        }
    }
    if answer.requires_human_review || !answer.claim_support_checked {
        lines.push("引用待核实。".into());
    }
    lines.join("\n")
}

fn print_outcome(result: Value) -> Result<()> {
    let rejected = matches!(
        result["status"].as_str(),
        Some("error" | "failed" | "blocked")
    ) || result
        .pointer("/output/audit/verdict")
        .and_then(Value::as_str)
        == Some("FAIL")
        || result.pointer("/output/status").and_then(Value::as_str) == Some("error")
        || result
            .pointer("/output/claim_audit_summary/gate_status")
            .and_then(Value::as_str)
            == Some("blocked");
    print_data(MeasurementJson::report(result))?;
    if rejected {
        return Err(Error::Invalid("结果未通过检查，请查看输出中的具体原因。"));
    }
    Ok(())
}
fn done() -> Result<()> {
    print_data(json!({"ok":true}))
}
fn select(library: &Library, ws: Option<&str>) -> Result<(Library, String)> {
    let w = library.workspace(required(ws)?)?;
    Ok((library.for_workspace(&w.id, &w.instance_id), w.id))
}
fn required(ws: Option<&str>) -> Result<&str> {
    ws.ok_or(Error::Invalid("请用 --workspace 指定工作区。"))
}

fn argument_error(kind: clap::error::ErrorKind) -> String {
    use clap::error::ErrorKind;
    // Clap's full diagnostic can echo an entire private question or key.
    let reason = match kind {
        ErrorKind::InvalidSubcommand => "无法识别子命令",
        ErrorKind::MissingRequiredArgument
        | ErrorKind::MissingSubcommand
        | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => "缺少必填参数或子命令",
        ErrorKind::ArgumentConflict => "指定的参数不能一起使用",
        ErrorKind::UnknownArgument => "无法识别参数",
        _ => "参数值或格式有误",
    };
    format!("[ERROR]CLI_ARGUMENT_PARSE_FAILED: {reason}，请使用 supermedicine --help 查看用法。")
}

pub fn run() -> Result<()> {
    let cli = Cli::try_parse().unwrap_or_else(|error| {
        if help::print_requested(&error) {
            std::process::exit(error.exit_code());
        }
        eprintln!("{}", argument_error(error.kind()));
        std::process::exit(error.exit_code());
    });
    // Pure conversions, preview and removal must not initialize a database.
    let command = match cli.command.unwrap_or(Command::Desktop) {
        Command::License { third_party } => {
            let text: &[u8] = if third_party {
                include_bytes!("../NATIVE_NOTICES.txt")
            } else {
                include_bytes!("../LICENSE")
            };
            return io::stdout()
                .lock()
                .write_all(text)
                .map_err(|_| Error::Internal);
        }
        Command::Test => return print_data(supermedicine::app::self_test()?),
        Command::Diagnose {
            ref topic,
            key: Some(_),
        } if topic != "config" => {
            return Err(Error::Invalid("--key 仅用于 diagnose config。"));
        }
        Command::Diagnose { topic, .. } if topic == "data" => {
            backup::require_all_workspaces(cli.workspace.as_deref())?;
            let root = backup::explicit_root(cli.data_dir.as_deref())?;
            return print_outcome(Library::inspect_native_data(root));
        }
        Command::Backup(cmd) => {
            backup::require_all_workspaces(cli.workspace.as_deref())?;
            return backup::run(cmd, cli.data_dir.as_deref());
        }
        Command::Workspace(Workspaces::InspectLegacyDb {
            source,
            backup,
            confirm,
        }) => {
            let report = Library::inspect_legacy_database(&source, backup.as_deref(), confirm)
                .map_err(Error::Invalid)?;
            return print_outcome(report);
        }
        Command::Harness(cmd) if cmd.offline() => {
            return harness::summarize(cmd, cli.workspace.as_deref());
        }
        Command::Adapter(options) => return print_data(supermedicine::adapters::run(options)),
        Command::External(external::Commands::Inspect { folder }) => {
            return print_data(supermedicine::external::inspect(&folder)?);
        }
        Command::Tool(Tools::Scan(options)) => return print_data(options.scan()?),
        Command::ExperimentRecord(Records::Templates) => {
            return print_data(supermedicine::records::catalog());
        }
        Command::Install { target, dry_run } => {
            return print_data(install::install(
                &target,
                &std::env::current_exe().map_err(|_| Error::Internal)?,
                dry_run,
            )?);
        }
        Command::Uninstall {
            target,
            confirm,
            dry_run,
        } => return print_data(install::uninstall(&target, confirm, dry_run)?),
        Command::Analyze => {
            return print_data(MeasurementJson::new(
                Analysis::from_json(&input(2 * 1024 * 1024)?)?.run()?,
            ));
        }
        Command::Figure { action, file } => {
            return print_outcome(figure::run(&action, file.as_deref())?);
        }
        Command::Standard { action } => {
            return print_outcome(citation::execute(&action, parse::<Value>()?)?);
        }
        other => other,
    };
    if matches!(command, Command::Tui { dry_run: false }) {
        terminal::require_interactive()?;
    }
    let (app, data_root) = App::open_user(cli.data_dir)?;
    let rt = tokio::runtime::Runtime::new().map_err(|_| Error::Internal)?;
    let ws = cli.workspace.as_deref();
    let library = &app.library;
    match command {
        Command::Status { verbose } => {
            let status = app.status()?;
            if let Some(line) = status_summary(&status, io::stdout().is_terminal(), verbose) {
                writeln!(io::stdout().lock(), "{line}").map_err(|_| Error::Internal)
            } else {
                print_data(status)
            }
        }
        Command::Diagnose { key: Some(key), .. } => print_data(app.diagnose_config_key(key)?),
        Command::Diagnose { topic, key: None } => print_data(app.diagnostics_for(&topic)?),
        Command::Init { import_llm_env } => {
            library.health()?;
            app.research.health()?;
            if import_llm_env {
                app.research.import_environment_provider()?;
                print_data(json!({"initialized":true,"imported_provider":true}))
            } else {
                print_data(json!({"initialized":true,"data_dir":data_root}))
            }
        }
        Command::Settings(Settings::Show) => print_data(app.settings()?),
        Command::Settings(Settings::LogLimit { bytes }) => log_limit(library, bytes),
        Command::Sandbox => print_data(json!({"permission":app.settings()?["permission"],
            "templates":"确认模板后会更新本地记录，不会执行代码。"})),
        Command::Desktop => {
            let outcome = desktop::run(app, &rt);
            rt.shutdown_timeout(std::time::Duration::from_secs(3));
            outcome
        }
        Command::Web {
            host,
            port,
            auth_token_file,
            tls_cert,
            tls_key,
            allow_shutdown,
        } => rt.block_on(async move {
            let service = web::Server::bind(
                (host, port).into(),
                auth_token_file.as_deref(),
                tls_cert.as_deref(),
                tls_key.as_deref(),
                allow_shutdown,
            )
            .await?;
            eprintln!(
                "[INFO]WEB_SERVER_STARTED: {}  ·  Ctrl+C 退出",
                service.origin()
            );
            service
                .serve(app, async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await
        }),
        Command::Tui { dry_run: true } => {
            print_data(json!({"runtime":"ratatui","status":app.status()?}))
        }
        Command::Tui { dry_run: false } => terminal::run(app, ws, &rt),
        Command::Workspace(cmd) => match cmd {
            Workspaces::List => print_data(library.workspaces()?),
            Workspaces::Init { name } => {
                print_data(library.create_workspace(required(ws)?, name.as_deref())?)
            }
            Workspaces::Show => print_data(library.workspace(required(ws)?)?),
            Workspaces::Delete { confirm } => {
                library.delete_workspace(required(ws)?, &confirm)?;
                done()
            }
            Workspaces::Migrate { project } => {
                print_data(library.import_legacy(&project, required(ws)?)?)
            }
            Workspaces::InspectLegacyDb { .. } => unreachable!(),
            Workspaces::MigrateGeneral { file, confirm } => {
                let imported = library.import_legacy_general(&file, confirm)?;
                print_data(json!({"imported":imported,"scope":"general"}))
            }
        },
        Command::Paper(cmd) => rt.block_on(papers(&app, ws, cmd)),
        Command::Collection(cmd) => collections::execute(library, ws, cmd),
        Command::Archive(cmd) => archives::execute(library, ws, cmd),
        Command::Run {
            task,
            json,
            allow_remote,
            agents,
            resume,
        } => {
            let current = library.workspace(required(ws)?)?;
            let multi = match agents {
                Some(Agents::Single) => false,
                Some(Agents::Multi) => true,
                None => library.multi_agent()?,
            };
            let options = source_options(&app.research, multi, resume, allow_remote);
            let answer = rt.block_on(app.ask(&current.id, &current.instance_id, &task, options))?;
            if json || !io::stdout().is_terminal() {
                print_data(answer)
            } else {
                writeln!(io::stdout().lock(), "{}", answer_summary(&answer))
                    .map_err(|_| Error::Internal)
            }
        }
        Command::Harness(cmd) => harness::checkpoint(cmd, &app, ws),
        Command::History { runs, monitor } => {
            let w = library.workspace(required(ws)?)?;
            if monitor {
                print_data(app.research.monitor(&w.instance_id)?)
            } else if runs {
                print_data(app.research.runs(&w.instance_id, 100)?)
            } else {
                print_data(
                    library
                        .for_workspace(&w.id, &w.instance_id)
                        .history(&w.id)?,
                )
            }
        }
        Command::MultiAgent(mode) => {
            match mode {
                Switch::Enable => library.set_multi_agent(true)?,
                Switch::Disable => library.set_multi_agent(false)?,
                Switch::Status => (),
            }
            print_data(json!({"enabled":library.multi_agent()?}))
        }
        Command::Llm(cmd) => models(&app, cmd, &rt),
        Command::Permission(cmd) => print_data(match cmd {
            Permissions::Roots => app.permission_status()?["authorized_external_roots"].take(),
            Permissions::Status => app.permission_status()?,
            Permissions::Mode {
                mode, confirm_full, ..
            } => app.permission_mode(&mode, confirm_full)?,
            Permissions::Authorize { path, prepare } => app.permission_authorize(&path, prepare)?,
            Permissions::Revoke { path } => app.permission_revoke(&path)?,
            Permissions::Check { path, operation } => app.permission_check(&path, &operation)?,
            Permissions::Inspect { path } => app.permission_inspect(&path)?,
        }),
        Command::SelfEvolve(cmd) => {
            let scoped;
            let library = if let Some(id) = ws {
                let w = library.workspace(id)?;
                scoped = library.for_workspace(id, &w.instance_id);
                &scoped
            } else {
                library
            };
            let record = match cmd {
                Artifacts::List => match ws {
                    Some(id) => artifacts::list_for(library, id)?,
                    None => artifacts::list(library)?,
                },
                Artifacts::Show { id } => artifacts::show(library, &id)?,
                Artifacts::Generate { instruction, kind } => artifacts::generate(
                    library,
                    json!({"instruction":instruction,"type":kind,"workspace_id":ws}),
                )?,
                Artifacts::Confirm { id } => artifacts::confirm(library, &id)?,
                Artifacts::Delete { id, confirm } => artifacts::delete(library, &id, &confirm)?,
            };
            print_data(record)
        }
        Command::External(command) => rt.block_on(external::execute(&app, required(ws)?, command)),
        Command::Tool(cmd) => {
            let (lib, ws) = select(library, ws)?;
            let result = match cmd {
                Tools::Init => native::initialize(&lib, &ws)?,
                Tools::List(options) => options.list(&lib, &ws)?,
                Tools::State { id: Some(id) } => native::state(&lib, &ws, "rust", &id)?,
                Tools::State { id: None } => native::states(&lib, &ws)?,
                Tools::History { id, limit } => {
                    native::history(&lib, &ws, id.as_deref(), usize::from(limit))?
                }
                Tools::Configure {
                    id,
                    expected_revision,
                    enabled,
                    preview_only,
                } => native::configure(
                    &lib,
                    &ws,
                    "rust",
                    &id,
                    native::Configuration {
                        expected_revision,
                        enabled,
                        preview_only,
                    },
                )?,
                Tools::Add { selections } => native::enable(&lib, &ws, &selections)?,
                Tools::Show { id } => native::show(&lib, &ws, "rust", &id)?,
                Tools::Prepare { id } | Tools::Run { id, dry_run: true } => native::prepare(
                    &lib,
                    &ws,
                    "rust",
                    &id,
                    json!({"dry_run":true,"parameters":parameters(&id, &input(2 * 1024 * 1024)?)?}),
                )?,
                Tools::Run { id, dry_run: false } => native::run(
                    &lib,
                    &ws,
                    "rust",
                    &id,
                    parameters(&id, &input(2 * 1024 * 1024)?)?,
                )?,
                Tools::Scan(_) => unreachable!(),
            };
            print_outcome(result)
        }
        Command::Experiment(command) => {
            let (lib, ws) = select(library, ws)?;
            studies::execute(&lib, &ws, command)
        }
        Command::ExperimentRecord(cmd) => {
            let (lib, ws) = select(library, ws)?;
            match cmd {
                Records::Templates => unreachable!(),
                Records::List { query, offset } => {
                    print_data(lib.study_records(&ws, &query, offset)?)
                }
                Records::Show { id } => print_data(lib.study_record(&ws, &id)?),
                Records::Export { id } => print_data(lib.study_record(&ws, &id)?.data),
                Records::Add => print_data(lib.save_study_record(&ws, None, parse()?)?),
                Records::Edit { id, revision } => {
                    print_data(lib.save_study_record(&ws, Some((&id, revision)), parse()?)?)
                }
                Records::Delete {
                    id,
                    revision,
                    confirm,
                } => {
                    lib.delete_study_record(&ws, &id, revision, &confirm)?;
                    done()
                }
            }
        }
        Command::Experience(cmd) => {
            let (lib, ws) = select(library, ws)?;
            match cmd {
                Notes::List { linked: true, .. } => print_data(lib.linked_notes(&ws)?),
                Notes::List {
                    include_general, ..
                } => print_data(lib.notes(&ws, include_general)?),
                Notes::Export {
                    format,
                    id,
                    revision,
                    include_general,
                    output,
                } => {
                    let notes = NoteExport {
                        format,
                        id,
                        revision,
                        include_general,
                    }
                    .select(&lib, &ws)?;
                    let bytes = match format {
                        NoteFormat::Json => {
                            let mut bytes =
                                serde_json::to_vec_pretty(&notes).map_err(|_| Error::Internal)?;
                            bytes.push(b'\n');
                            bytes
                        }
                        NoteFormat::Markdown => NoteExport::markdown(&notes).into_bytes(),
                    };
                    if let Some(file) = output {
                        save_export(&file, &bytes)?;
                        done()
                    } else {
                        output::stdout()
                            .write_all(&bytes)
                            .map_err(|_| Error::Internal)
                    }
                }
                Notes::Show { id } => print_data(lib.note(&ws, &id)?),
                Notes::Source { id, revision } => print_data(lib.note_source(&ws, &id, revision)?),
                Notes::Add => print_data(lib.save_note(&ws, None, parse::<NoteEdit>()?)?),
                Notes::Edit { id } => {
                    print_data(lib.save_note(&ws, Some(&id), parse::<NoteEdit>()?)?)
                }
                Notes::Delete {
                    id,
                    confirm,
                    general,
                    revision,
                } => {
                    lib.delete_note(
                        &ws,
                        &id,
                        if general {
                            Scope::General
                        } else {
                            Scope::Workspace
                        },
                        &confirm,
                        revision,
                    )?;
                    done()
                }
                Notes::Suggest { summary } => print_data(journal::suggest(&summary)?),
            }
        }
        Command::Log(cmd) => logs::run(cmd, library, &rt),
        Command::Install { .. }
        | Command::Backup(_)
        | Command::License { .. }
        | Command::Test
        | Command::Adapter(_)
        | Command::Uninstall { .. }
        | Command::Analyze
        | Command::Standard { .. }
        | Command::Figure { .. } => unreachable!(),
    }
}

fn log_limit(library: &Library, bytes: Option<i64>) -> Result<()> {
    if let Some(n) = bytes {
        library.set_log_limit(n)?;
    }
    print_data(library.log_limit()?)
}
fn models(app: &App, cmd: Models, rt: &tokio::runtime::Runtime) -> Result<()> {
    let models = &app.research;
    match cmd {
        #[cfg(unix)]
        Models::CreateKeyFile { path } => {
            models.create_model_key_file(&path)?;
            print_data(json!({"created":true}))
        }
        #[cfg(unix)]
        Models::ProtectLegacyKeys => {
            let count = models.protect_legacy_model_keys()?;
            print_data(json!({"protected":count}))
        }
        Models::Installed(options) => rt.block_on(ollama::run(models, options)),
        Models::Show { provider } => print_data(
            models
                .providers()?
                .into_iter()
                .find(|p| p.provider == provider)
                .ok_or(Error::Missing)?,
        ),
        Models::Status => print_data(models.status()),
        Models::List => print_data(models.providers()?),
        Models::Switch { provider } => {
            models.select_provider(&provider)?;
            print_data(models.status())
        }
        Models::Delete { provider, confirm } => {
            if confirm != provider {
                return Err(Error::Invalid("请在 --confirm 中重复提供商名称。"));
            }
            models.delete_provider(&provider)?;
            done()
        }
        Models::Add {
            provider,
            model,
            base_url,
            api_format,
            key_stdin,
            clear_api_key,
        } => {
            let api_key = if key_stdin {
                let raw = zeroize::Zeroizing::new(input(4098)?);
                let value = credential_input::single_line(&raw, 4096).ok_or(Error::Invalid(
                    "请通过标准输入提供一行有效密钥。要移除已保存的密钥，请使用 --clear-api-key。",
                ))?;
                Some(value.to_owned())
            } else {
                None
            };
            print_data(models.save_provider(ProviderEdit {
                provider,
                model,
                base_url,
                api_format,
                api_key,
                clear_api_key,
            })?)
        }
    }
}
async fn papers(app: &App, ws: Option<&str>, cmd: Papers) -> Result<()> {
    if let Papers::Online {
        query,
        source,
        limit,
    } = &cmd
    {
        app.research.authorize_online()?;
        return print_data(online::search(source, query, *limit).await?);
    }
    let (lib, ws) = select(&app.library, ws)?;
    match cmd {
        Papers::List => print_data(lib.papers(&ws)?),
        Papers::Show { id } => print_data(lib.paper(&ws, &id)?),
        Papers::Import { file, title } => print_data(lib.import_file_with_metadata(
            &ws,
            &file,
            Metadata {
                title,
                ..Default::default()
            },
        )?),
        Papers::Edit { id, updated_at } => {
            print_data(lib.update_paper(&ws, &id, &updated_at, parse::<Metadata>()?)?)
        }
        Papers::Delete { id, confirm } => {
            lib.delete_paper(&ws, &id, &confirm)?;
            done()
        }
        Papers::Page { id, page } => print_data(lib.page(&ws, &id, page)?),
        Papers::Export { id, file } => {
            let data = lib.original(&ws, &id)?;
            save_export(&file, &data)?;
            done()
        }
        Papers::Search {
            query,
            limit,
            diagnostics,
        } => {
            let report = lib.search_report(&ws, &query, limit)?;
            if diagnostics {
                print_data(report)
            } else {
                print_data(report.hits)
            }
        }
        Papers::ImportOnline {
            source,
            external_id,
        } => {
            app.research.authorize_online()?;
            print_data(online::import(&lib, &ws, &source, &external_id).await?)
        }
        Papers::Enrich {
            id,
            updated_at,
            confirm_enrich,
        } => {
            if !confirm_enrich {
                return Err(Error::Invalid(
                    "元数据补全需要 --confirm-enrich 同意向外部服务发送标识符。",
                ));
            }
            app.research.authorize_online()?;
            print_data(online::enrich(&lib, &ws, &id, &updated_at).await?)
        }
        Papers::Online { .. } => unreachable!(),
    }
}
#[test]
fn note_exports_require_a_valid_selection_and_never_overwrite_files() {
    assert!(Cli::try_parse_from(["sm", "experience", "export", "--revision", "3"]).is_err());
    assert!(matches!(
        Cli::try_parse_from([
            "sm",
            "experience",
            "export",
            "--format",
            "md",
            "--id",
            "one",
            "--revision",
            "3",
            "-o",
            "笔记.md"
        ])
        .unwrap()
        .command,
        Some(Command::Experience(Notes::Export {
            format: NoteFormat::Markdown,
            revision: Some(3),
            include_general: false,
            ..
        }))
    ));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("笔记.md");
    save_export(&file, "已保存".as_bytes()).unwrap();
    assert!(save_export(&file, b"replacement").is_err());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "已保存");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn terminal_answers_preserve_citation_numbers_without_printing_excerpts() {
    use supermedicine::research::Evidence;
    assert!(matches!(
        Cli::try_parse_from(["sm", "ask", "question", "--json"])
            .unwrap()
            .command,
        Some(Command::Run { json: true, .. })
    ));
    let answer = Answer {
        text: "结果 [2]\u{1b}[2J".into(),
        citations: vec![2],
        sources: ["未引用", "论文\n标题"]
            .into_iter()
            .map(|title| Evidence {
                paper_id: "id".into(),
                title: title.into(),
                page: 4,
                text: "原文".into(),
            })
            .collect(),
        model: String::new(),
        roles: Vec::new(),
        run_id: String::new(),
        usage: Default::default(),
        requires_human_review: true,
        claim_support_checked: false,
    };
    let visible = answer_summary(&answer);
    assert!(visible.contains("[2] 论文 标题 · 第 4 页\n引用待核实。"));
    assert!(!visible.contains(['\u{1b}', '\r']));
    assert!(!visible.contains("未引用"));
    assert!(!visible.contains("原文"));
}

#[test]
fn status_keeps_pipes_and_explicit_json_machine_readable() {
    for option in ["--json", "--verbose", "-v"] {
        assert!(matches!(
            Cli::try_parse_from(["sm", "status", option])
                .unwrap()
                .command,
            Some(Command::Status { verbose: true })
        ));
    }
    let status = json!({
        "workspace_count": 2, "paper_count": 9,
        "model": {"configured": false, "provider": "private-name"},
        "required_runtime": {"harness": {"healthy": true}, "rag": {"healthy": false}},
    });
    assert!(status_summary(&status, false, false).is_none());
    assert!(status_summary(&status, true, true).is_none());
    let line = status_summary(&status, true, false).unwrap();
    assert!(line.contains("工作区 2 · 论文 9 · 模型 未配置 · Harness OK · RAG FAIL"));
    assert!(!line.contains("private-name"));
    assert_eq!(line.lines().count(), 1);
}

#[test]
fn old_database_read_is_default_and_raw_copy_requires_both_options() {
    let args = |extra: &[&str]| {
        Cli::try_parse_from(
            ["sm", "workspace", "inspect-legacy-db", "old"]
                .into_iter()
                .chain(extra.iter().copied()),
        )
    };
    assert!(args(&[]).is_ok());
    assert!(args(&["--backup", "new.db", "--confirm"]).is_ok());
    assert!(args(&["--backup", "new.db"]).is_err());
    assert!(args(&["--confirm"]).is_err());
}

#[test]
fn web_accepts_only_complete_https_options_and_a_single_ip() {
    let parse = |extra: &[&str]| {
        Cli::try_parse_from(["sm", "web"].into_iter().chain(extra.iter().copied()))
    };
    assert!(matches!(parse(&[]).unwrap().command, Some(Command::Web {
        host, port: 8000, auth_token_file: None, tls_cert: None, tls_key: None, allow_shutdown: false
    }) if host.is_loopback()));
    assert!(parse(&["--host", "127.0.0.1", "--port", "0", "--allow-shutdown"]).is_ok());
    assert!(parse(&["--host", "https://example.test"]).is_err());
    assert!(parse(&["--tls-cert", "cert"]).is_err());
    assert!(parse(&["--tls-key", "key"]).is_err());
    assert!(parse(&["--auth-token-file", "token"]).is_err());
    assert!(parse(&["--auth-token-file", "token", "--tls-cert", "cert"]).is_err());
    let mut args = vec![
        "--host",
        "2001:db8::1",
        "--auth-token-file",
        "token",
        "--tls-cert",
        "cert",
        "--tls-key",
        "key",
    ];
    assert!(parse(&args).is_ok());
    args.push("--allow-shutdown");
    assert!(parse(&args).is_err());
}

#[test]
fn check_command_contract() {
    use clap::CommandFactory;
    Cli::command().debug_assert();
    assert!(Cli::try_parse_from(["sm", "paper", "list", "--workspace", "a"]).is_ok());
    assert!(Cli::try_parse_from(["sm", "workspace", "delete", "-w", "a"]).is_err());
    assert!(Cli::try_parse_from(["sm", "run", "q", "--allow-remote=false"]).is_err());
    let error = Cli::try_parse_from(["sm", "run", "q", "--unknown-private-value"])
        .err()
        .unwrap();
    assert!(error.use_stderr());
    assert_eq!(error.exit_code(), 2);
    let line = argument_error(error.kind());
    assert!(line.starts_with("[ERROR]CLI_ARGUMENT_PARSE_FAILED: "));
    assert!(!line.contains("private-value"));
    assert!(
        !Cli::try_parse_from(["sm", "--help"])
            .err()
            .unwrap()
            .use_stderr()
    );
}

#[test]
fn commands_and_options_have_localized_help() {
    help::check_help_tree::<Cli>();
}
