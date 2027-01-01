use clap::{Parser, Subcommand, ValueEnum};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    io::{self, IsTerminal, Read, Write},
    path::PathBuf,
};
use supermedicine::{
    analysis::Analysis,
    app::{App, Error, Result, source_options},
    artifacts, citation, desktop, figure, install,
    journal::{self, NoteEdit, Scope},
    library::{Library, Metadata},
    online,
    research::{Answer, ProviderEdit},
    terminal, tools, web,
};

fn help_color() -> clap::ColorChoice {
    if std::env::var_os("NO_COLOR").is_some() || std::env::var("TERM").as_deref() == Ok("dumb") {
        clap::ColorChoice::Never
    } else {
        clap::ColorChoice::Auto
    }
}

#[derive(Parser)]
#[command(
    name = "supermedicine",
    version,
    color = help_color(),
    about = "SuperMedicine · 文献、证据复核与统计"
)]
struct Cli {
    /// 原生数据库目录
    #[arg(long, global = true, env = "SM_DATA_DIR")]
    data_dir: Option<PathBuf>,
    /// 目标工作区 ID
    #[arg(long, short = 'w', global = true)]
    workspace: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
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
    Diagnose,
    /// 用独立临时数据检查内置文献库、工具和审计服务
    Test,
    /// 初始化原生数据目录，检查现有数据库
    Init,
    /// 查看设置和日志容量
    #[command(subcommand)]
    Settings(Settings),
    /// 查看权限和模板边界
    Sandbox,
    /// 在本机启动工作台
    Web {
        #[arg(long, default_value_t = 8000)]
        port: u16,
        /// 允许同机管理程序通过本地 API 正常关闭此服务
        #[arg(long)]
        allow_shutdown: bool,
    },
    /// 在 Windows 原生窗口打开工作台
    Desktop,
    /// 进入终端工作台
    Tui {
        #[arg(long)]
        dry_run: bool,
    },
    /// 管理独立文献库
    #[command(subcommand)]
    Workspace(Workspaces),
    /// 导入、编辑、检索和回看原文
    #[command(subcommand)]
    Paper(Papers),
    /// 只根据当前工作区文献回答问题
    #[command(alias = "ask")]
    Run {
        task: String,
        /// 输出完整回答、来源、用量和复核信息。重定向或管道默认使用此格式
        #[arg(long)]
        json: bool,
        /// 允许本次将问题和证据发送给当前远程模型
        #[arg(long)]
        allow_remote: bool,
        #[arg(long, value_enum)]
        agents: Option<Agents>,
        #[arg(long)]
        resume: bool,
    },
    /// 查看问答活动或恢复记录
    History {
        #[arg(long, conflicts_with = "monitor")]
        runs: bool,
        #[arg(long)]
        monitor: bool,
    },
    /// 管理经过复核的笔记
    #[command(subcommand)]
    Experience(Notes),
    /// 管理实验记录与结果档案
    #[command(subcommand)]
    ExperimentRecord(Records),
    /// 管理模型。密钥只从标准输入接收
    #[command(subcommand)]
    Llm(Models),
    /// 查看和切换四角色复核
    #[command(subcommand)]
    MultiAgent(Switch),
    /// 查看、预检或执行内置的本地工具
    #[command(subcommand)]
    Tool(Tools),
    /// 预览、复核和管理工作说明与静态模板，不执行脚本
    #[command(subcommand, alias = "self-evolution")]
    SelfEvolve(Artifacts),
    /// 查看本机服务权限范围
    #[command(subcommand)]
    Permission(Permissions),
    /// 从标准输入读取带 action 的统计 JSON
    Analyze,
    /// 从标准输入读取引用或写作规范参数
    Standard { action: String },
    /// 从标准输入读取绘图数据，输出图表和质量检查结果
    Figure {
        #[arg(default_value = "figure.workflow")]
        action: String,
    },
    /// 管理应用日志
    #[command(subcommand)]
    Log(Logs),
    /// 安装或更新当前原生程序
    Install {
        target: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    /// 只移除已登记的程序，保留工作区
    Uninstall {
        target: PathBuf,
        #[arg(long)]
        confirm: bool,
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
    Status,
    Roots,
}
#[derive(Subcommand)]
enum Settings {
    Show,
    LogLimit { bytes: Option<i64> },
}
#[derive(Subcommand)]
enum Artifacts {
    List,
    Show {
        id: String,
    },
    Generate {
        instruction: String,
        #[arg(long, default_value = "markdown")]
        kind: String,
    },
    Confirm {
        id: String,
    },
    Delete {
        id: String,
        #[arg(long)]
        confirm: String,
    },
}
#[derive(Subcommand)]
enum Tools {
    Scan,
    Init,
    List,
    Add {
        #[arg(required = true)]
        selections: Vec<String>,
    },
    Show {
        id: String,
    },
    /// 从标准输入读取参数 JSON。只预检，不计算
    Prepare {
        id: String,
    },
    /// 仅执行已在当前工作区启用的原生动作
    Run {
        id: String,
        #[arg(long)]
        dry_run: bool,
    },
}
#[derive(Subcommand)]
enum Workspaces {
    Init {
        #[arg(long)]
        name: Option<String>,
    },
    List,
    Show,
    Delete {
        #[arg(long)]
        confirm: String,
    },
    /// 从指定旧项目只读导入文献，拒绝覆盖已有工作区
    Migrate {
        project: PathBuf,
    },
}
#[derive(Subcommand)]
enum Papers {
    Import {
        file: PathBuf,
        #[arg(long)]
        title: Option<String>,
    },
    List,
    Show {
        id: String,
    },
    /// 从标准输入读取要更新的元数据 JSON
    Edit {
        id: String,
        #[arg(long)]
        updated_at: String,
    },
    Delete {
        id: String,
        #[arg(long)]
        confirm: String,
    },
    Search {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    Page {
        id: String,
        page: u32,
    },
    /// 从文献库导出原文件，不覆盖同名文件
    Export {
        id: String,
        file: PathBuf,
    },
    /// 向 PubMed 或 Crossref 发送检索词
    Online {
        query: String,
        #[arg(long, default_value = "pubmed")]
        source: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    ImportOnline {
        source: String,
        external_id: String,
    },
    /// 发送 DOI 或 PMID 到文献服务，补齐空缺字段
    Enrich {
        id: String,
        /// 同意将标识符发送至外部文献服务
        #[arg(long)]
        confirm_enrich: bool,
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
        #[arg(long, default_value = "")]
        query: String,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    Show {
        id: String,
    },
    /// 将可复用的记录 JSON 写入标准输出
    Export {
        id: String,
    },
    /// 从标准输入读取记录 JSON
    Add,
    /// 从标准输入读取完整记录 JSON，指定原修订号
    Edit {
        id: String,
        #[arg(long)]
        revision: i64,
    },
    Delete {
        id: String,
        #[arg(long)]
        revision: i64,
        #[arg(long)]
        confirm: String,
    },
}
#[derive(Subcommand)]
enum Notes {
    #[command(alias = "export")]
    List {
        #[arg(long)]
        include_general: bool,
    },
    #[command(alias = "view")]
    Show {
        id: String,
    },
    /// 从标准输入读取 title、summary、tags 等 JSON 字段，需要 confirm=true
    Add,
    /// 从标准输入读取部分字段、scope 和原 revision
    Edit {
        id: String,
    },
    Delete {
        id: String,
        #[arg(long)]
        confirm: String,
        #[arg(long)]
        general: bool,
        /// 从最近一次查看的笔记中读取 revision，防止误删新版本
        #[arg(long)]
        revision: u64,
    },
    Suggest {
        summary: String,
    },
}
#[derive(Subcommand)]
enum Switch {
    Status,
    Enable,
    Disable,
}
#[derive(Subcommand)]
enum Models {
    Show {
        provider: String,
    },
    List,
    Status,
    Add {
        provider: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        base_url: String,
        #[arg(long, default_value = "openai")]
        api_format: String,
        #[arg(long, conflicts_with = "clear_api_key")]
        key_stdin: bool,
        #[arg(long)]
        clear_api_key: bool,
    },
    Switch {
        provider: String,
    },
    Delete {
        provider: String,
        #[arg(long)]
        confirm: String,
    },
}
#[derive(Subcommand)]
enum Logs {
    List,
    Location,
    /// 读取最近记录并持续显示新增日志。按 Ctrl+C 退出。
    Follow,
    #[command(alias = "show")]
    View,
    Write {
        message: String,
    },
    Limit {
        bytes: Option<i64>,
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
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &data).map_err(|_| Error::Internal)?;
    writeln!(out).map_err(|_| Error::Internal)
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
            .filter(|&c| {
                c == '\n'
                    || c == '\t'
                    || !c.is_control()
                        && !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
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
    print_data(result)?;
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
fn root(path: Option<PathBuf>) -> Result<PathBuf> {
    path.or_else(|| {
        directories::ProjectDirs::from("org", "SuperMedicine", "SuperMedicine")
            .map(|p| p.data_local_dir().join("native"))
    })
    .filter(|p| !p.as_os_str().is_empty())
    .ok_or(Error::Invalid("请设置 --data-dir。"))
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
        if !error.use_stderr() {
            error.exit();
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
        Command::Analyze => return print_data(parse::<Analysis>()?.run()?),
        Command::Figure { action } => {
            return print_outcome(figure::execute(&action, parse::<Value>()?)?);
        }
        Command::Standard { action } => {
            return print_outcome(citation::execute(&action, parse::<Value>()?)?);
        }
        other => other,
    };
    let data_root = root(cli.data_dir)?;
    let app = App::open(&data_root)?;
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
        Command::Diagnose => print_data(app.diagnostics()?),
        Command::Init => {
            library.health()?;
            app.research.health()?;
            print_data(json!({"initialized":true,"data_dir":data_root}))
        }
        Command::Settings(Settings::Show) => print_data(app.settings()?),
        Command::Settings(Settings::LogLimit { bytes }) => log_limit(library, bytes),
        Command::Sandbox => {
            print_data(json!({"permission":supermedicine::app::permission_status(),
            "templates":"确认模板后会更新本地记录，不会执行代码。"}))
        }
        Command::Desktop => {
            let outcome = desktop::run(app, &rt);
            rt.shutdown_timeout(std::time::Duration::from_secs(3));
            outcome
        }
        Command::Web {
            port,
            allow_shutdown,
        } => rt.block_on(async move {
            let tcp = web::listen(port).await?;
            eprintln!(
                "[INFO]WEB_SERVER_STARTED: http://{}  ·  Ctrl+C 退出",
                tcp.local_addr().map_err(|_| Error::Internal)?
            );
            web::serve_with_control(app, tcp, allow_shutdown, async {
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
        },
        Command::Paper(cmd) => rt.block_on(papers(&app, ws, cmd)),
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
        Command::Llm(cmd) => models(&app, cmd),
        Command::Permission(Permissions::Roots) => print_data(json!([])),
        Command::Permission(Permissions::Status) => {
            print_data(supermedicine::app::permission_status())
        }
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
        Command::Tool(Tools::Scan) => print_data(tools::scan(None)?),
        Command::Tool(cmd) => {
            let (lib, ws) = select(library, ws)?;
            let result = match cmd {
                Tools::Init => tools::initialize(&lib, &ws)?,
                Tools::List => tools::list(&lib, &ws, None)?,
                Tools::Add { selections } => tools::enable(&lib, &ws, &selections)?,
                Tools::Show { id } => tools::show(&lib, &ws, "rust", &id)?,
                Tools::Prepare { id } | Tools::Run { id, dry_run: true } => tools::prepare(
                    &lib,
                    &ws,
                    "rust",
                    &id,
                    json!({"dry_run":true,"parameters":parse::<Value>()?}),
                )?,
                Tools::Run { id, dry_run: false } => {
                    tools::run(&lib, &ws, "rust", &id, parse::<Value>()?)?
                }
                Tools::Scan => unreachable!(),
            };
            print_outcome(result)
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
                Notes::List { include_general } => print_data(lib.notes(&ws, include_general)?),
                Notes::Show { id } => print_data(lib.note(&ws, &id)?),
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
        Command::Log(cmd) => match cmd {
            Logs::List => print_data(if library.logs()?.is_empty() {
                vec![]
            } else {
                vec!["research.log"]
            }),
            Logs::Location => {
                print_data(json!({"database":data_root.join("library.sqlite3"),"table":"journal"}))
            }
            Logs::Follow => rt.block_on(follow(library)),
            Logs::View => print_data(library.logs()?),
            Logs::Write { message } => {
                library.write_log(&message)?;
                done()
            }
            Logs::Limit { bytes } => log_limit(library, bytes),
        },
        Command::Install { .. }
        | Command::License { .. }
        | Command::Test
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
async fn follow(library: &Library) -> Result<()> {
    let mut cursor = None;
    let mut signal = std::pin::pin!(tokio::signal::ctrl_c());
    loop {
        let lines = library.log_entries(cursor)?;
        {
            let mut out = io::stdout().lock();
            for (id, line) in lines {
                writeln!(out, "{line}").map_err(|_| Error::Internal)?;
                cursor = Some(id);
            }
            out.flush().map_err(|_| Error::Internal)?;
        }
        if let Ok(result) =
            tokio::time::timeout(std::time::Duration::from_millis(450), signal.as_mut()).await
        {
            return result.map_err(|_| Error::Invalid("无法监听中断信号。"));
        }
    }
}
fn models(app: &App, cmd: Models) -> Result<()> {
    let models = &app.research;
    match cmd {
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
                Some(input(4096)?.trim().to_string())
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
            let parent = file
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|_| Error::Internal)?;
            tmp.write_all(&data)
                .and_then(|()| tmp.as_file().sync_all())
                .map_err(|_| Error::Internal)?;
            tmp.persist_noclobber(&file)
                .map_err(|_| Error::Invalid("导出失败，请选择一个未使用的文件名。"))?;
            done()
        }
        Papers::Search { query, limit } => print_data(lib.search(&ws, &query, limit)?),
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
