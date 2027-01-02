//! No host paths are exposed by list/location. Only an explicit, confirmed
//! migration accepts a path. --file always denotes a logical journal view.
use super::{Error, Library, Result, input, log_limit, print_data};
use clap::{Args, Subcommand};
use serde_json::json;
use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
    time::Duration,
};
use supermedicine::journal::logs::{Filter, Origin};
use tokio::runtime::Runtime;

#[derive(Args, Default)]
pub(super) struct Select {
    /// 同一启动或调用方指定的会话
    #[arg(long, conflicts_with = "file")]
    session_id: Option<String>,
    /// log list 返回的逻辑报告名，不接受本机路径
    #[arg(long)]
    file: Option<String>,
    /// 按日志级别筛选
    #[arg(long, alias = "severity")]
    level: Option<String>,
    /// 按日志来源筛选
    #[arg(long)]
    source: Option<String>,
    /// 按事件名称筛选
    #[arg(long)]
    event: Option<String>,
}
impl Select {
    fn filter(self) -> Result<Filter> {
        let mut filter = Filter {
            session_id: self.session_id,
            source: self.source,
            level: self.level,
            event: self.event,
        };
        if let Some(name) = self.file {
            filter.select_file(&name)?
        }
        Ok(filter.normalized()?)
    }
}
#[derive(Args)]
pub(super) struct Read {
    #[command(flatten)]
    select: Select,
    /// 最近条数，范围 1–500
    #[arg(long, default_value_t = 500)]
    max_entries: usize,
    /// 每条日志只占一行
    #[arg(long)]
    max_lines: Option<usize>,
    /// 仅显示该条目编号之后的内容
    #[arg(long)]
    after: Option<i64>,
    /// 查看时输出结构化 JSON，跟随时每行一个 JSON 对象
    #[arg(long)]
    json: bool,
}
impl Read {
    fn limit(&self) -> Result<usize> {
        if !(1..=500).contains(&self.max_entries) || self.max_lines == Some(0) {
            return Err(Error::Invalid("每页可读取 1 至 500 条日志。"));
        }
        Ok(self.max_lines.unwrap_or(500).min(self.max_entries))
    }
}
#[derive(Subcommand)]
pub(super) enum Commands {
    /// 列出最近 500 个会话及其逻辑报告名
    List(Select),
    /// 查看受限数据库内的逻辑位置
    Location(Select),
    /// 读取最近记录，随后持续跟随。Ctrl+C 退出
    Follow {
        #[command(flatten)]
        read: Read,
        /// 轮询秒数。零间隔仅可用于有限次读取
        #[arg(long, default_value_t = 1.0)]
        interval: f64,
        /// 读取一次后退出
        #[arg(long, conflicts_with = "iterations")]
        once: bool,
        /// 达到指定轮询次数后退出
        #[arg(long)]
        iterations: Option<u32>,
        /// 兼容旧命令。输出始终追加，不清屏
        #[arg(long)]
        no_clear: bool,
    },
    /// 查看最近的日志条目
    #[command(alias = "show")]
    View(Read),
    /// 写入手工事件。敏感输入可通过 --stdin 避免出现在命令行
    Write {
        /// 要记录的日志消息
        #[arg(conflicts_with_all=["message","stdin"])]
        text: Option<String>,
        /// 通过选项提供日志消息
        #[arg(long, conflicts_with = "stdin")]
        message: Option<String>,
        /// 从标准输入读取日志消息
        #[arg(long)]
        stdin: bool,
        /// 指定日志所属的会话 ID
        #[arg(long)]
        session_id: Option<String>,
        /// 要写入的日志级别
        #[arg(long, alias = "severity", default_value = "INFO")]
        level: String,
    },
    /// 显式导入旧版 .log 或会话报告 .json，不改动来源文件
    Migrate {
        /// 旧版日志或会话报告文件
        #[arg(long)]
        file: PathBuf,
        /// 确认将日志导入当前数据库
        #[arg(long)]
        confirm: bool,
    },
    /// 查看或调整日志容量上限
    Limit {
        /// 新的字节上限，调低后会清理超额旧日志
        bytes: Option<i64>,
    },
}

pub(super) fn run(cmd: Commands, lib: &Library, rt: &Runtime) -> Result<()> {
    match cmd {
        Commands::List(select) => print_data(lib.log_reports(&select.filter()?)?),
        Commands::Location(select) => {
            let filter = select.filter()?;
            print_data(
                json!({"storage":"sqlite","database":"library.sqlite3","table":"journal",
                "file":filter.file(),"filter":filter,"logical":true,"max_total_bytes":lib.log_limit()?}),
            )
        }
        Commands::View(read) => {
            let limit = read.limit()?;
            let filter = read.select.filter()?;
            let page = lib.read_logs(&filter, read.after, limit)?;
            if read.json {
                print_data(page)
            } else if io::stdout().is_terminal() {
                let mut out = super::output::stdout();
                for entry in page.entries {
                    writeln!(out, "{}", entry.display()).map_err(|_| Error::Internal)?;
                }
                Ok(())
            } else {
                // Existing consumers read one JSON string from the pipe.
                print_data(page.text())
            }
        }
        Commands::Write {
            text,
            message,
            stdin,
            session_id,
            level,
        } => {
            let message = if stdin {
                input(16 * 1024)?
            } else {
                text.or(message)
                    .ok_or(Error::Invalid("请填写日志消息或使用 --stdin。"))?
            };
            print_data(lib.append_log(&message, session_id.as_deref(), &level, Origin::Cli)?)
        }
        Commands::Migrate { file, confirm } => print_data(lib.import_log(&file, confirm)?),
        Commands::Limit { bytes } => log_limit(lib, bytes),
        Commands::Follow {
            read,
            interval,
            once,
            iterations,
            ..
        } => {
            let periods = if once { Some(1) } else { iterations };
            if !interval.is_finite()
                || !(0.0..=3600.).contains(&interval)
                || periods.is_some_and(|n| !(1..=100000).contains(&n))
                || (interval < 0.05 && periods.is_none_or(|n| n > 100))
            {
                return Err(Error::Invalid(
                    "轮询间隔应为 0.05 至 3600 秒，短间隔仅适用于 1 至 100 次测试。",
                ));
            }
            rt.block_on(follow(
                lib,
                read,
                Duration::from_secs_f64(interval),
                periods,
            ))
        }
    }
}

async fn follow(
    lib: &Library,
    read: Read,
    interval: Duration,
    mut remaining: Option<u32>,
) -> Result<()> {
    let limit = read.limit()?;
    let filter = read.select.filter()?;
    let mut cursor = read.after;
    let mut signal = std::pin::pin!(tokio::signal::ctrl_c());
    loop {
        let page = lib.read_logs(&filter, cursor, limit)?;
        {
            let mut stdout = super::output::stdout();
            for row in page.entries {
                let line = if read.json {
                    serde_json::to_string(&row).map_err(|_| Error::Internal)?
                } else {
                    row.display()
                };
                if let Err(e) = writeln!(stdout, "{line}") {
                    return if e.kind() == io::ErrorKind::BrokenPipe {
                        Ok(())
                    } else {
                        Err(Error::Internal)
                    };
                }
            }
            stdout.flush().map_err(|_| Error::Internal)?;
        }
        cursor = Some(page.cursor);
        if let Some(n) = remaining.as_mut() {
            *n -= 1;
            if *n == 0 {
                return Ok(());
            }
        }
        let wait = if page.more { Duration::ZERO } else { interval };
        if let Ok(result) = tokio::time::timeout(wait, signal.as_mut()).await {
            return result.map_err(|_| Error::Invalid("无法监听中断信号。"));
        }
    }
}
