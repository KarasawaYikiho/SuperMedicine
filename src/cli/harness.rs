//! External JSONL never enters the native Harness. Select a single bounded
//! source explicitly and finish before opening any database or provider.
use super::{App, Error, Result, input, print_data, required};
use clap::{Args, Subcommand};
use std::path::PathBuf;
use supermedicine::research::Research;

#[derive(Args)]
pub(super) struct Source {
    /// 本机普通 .jsonl 文件，最大 8 MiB
    #[arg(long, required_unless_present = "stdin", conflicts_with = "stdin")]
    file: Option<PathBuf>,
    /// 从标准输入读取 UTF-8 JSONL
    #[arg(long)]
    stdin: bool,
    /// 仅统计该角色，区分大小写
    #[arg(long)]
    agent_id: Option<String>,
}

#[derive(Subcommand)]
pub(super) enum Commands {
    /// 用 history --runs 中的任务 ID 检查指定工作区内的历次尝试
    Checkpoint {
        /// 要核验的任务 ID
        #[arg(long, visible_alias = "run-id")]
        task_id: String,
    },
    /// 离线统计权限决定、拒绝操作及每个角色的高频活动，不写入工作区
    Audit {
        #[command(flatten)]
        source: Source,
        /// 整份输入中单个角色的记录数超过此值即提示
        #[arg(long, default_value_t = 100)]
        anomaly_threshold: u64,
    },
    /// 离线统计耗时、成功率百分比、重试和连续失败，不写入工作区
    Performance {
        #[command(flatten)]
        source: Source,
    },
}
impl Commands {
    pub(super) fn offline(&self) -> bool {
        !matches!(self, Self::Checkpoint { .. })
    }
}

pub(super) fn summarize(command: Commands, workspace: Option<&str>) -> Result<()> {
    if workspace.is_some() {
        return Err(Error::Invalid(
            "离线统计仅使用指定的输入文件或标准输入，请移除 --workspace。",
        ));
    }
    let (source, threshold) = match command {
        Commands::Audit {
            source,
            anomaly_threshold,
        } => (source, Some(anomaly_threshold)),
        Commands::Performance { source } => (source, None),
        Commands::Checkpoint { .. } => return Err(Error::Internal),
    };
    let text = source.stdin.then(|| input(8 * 1024 * 1024)).transpose()?;
    let file = source.file.as_deref();
    let agent = source.agent_id.as_deref();
    let report = if let Some(limit) = threshold {
        Research::offline_audit(file, text.as_deref(), agent, limit)
    } else {
        Research::offline_performance(file, text.as_deref(), agent)
    }
    .map_err(|_| {
        Error::Invalid(concat!(
            "请检查角色或 JSONL 输入。仅支持本机普通文件或 UTF-8 标准输入，",
            "最多 8 MiB、10 万行、4096 个角色。"
        ))
    })?;
    print_data(report)
}

pub(super) fn checkpoint(command: Commands, app: &App, workspace: Option<&str>) -> Result<()> {
    let Commands::Checkpoint { task_id } = command else {
        return Err(Error::Internal);
    };
    let current = app.library.workspace(required(workspace)?)?;
    let report = app
        .research
        .checkpoint(&current.instance_id, &task_id)
        .map_err(|e| match e {
            supermedicine::research::ResearchError::Input => {
                Error::Invalid("请从 history --runs 复制任务 UUID。")
            }
            supermedicine::research::ResearchError::NoCheckpoint => {
                Error::Invalid("当前工作区找不到该任务。")
            }
            _ => e.into(),
        })?;
    print_data(report)
}

#[cfg(test)]
mod tests {
    use super::super::{Cli, Command};
    use clap::Parser;
    #[test]
    fn offline_harness_requires_one_explicit_source_and_never_accepts_task_flags() {
        for args in [
            &["audit"][..],
            &["performance", "--stdin", "--file", "private.jsonl"],
            &["audit", "--stdin", "--task-id", "id"],
            &["checkpoint", "--stdin"],
            &["audit", "--stdin", "--anomaly-threshold", "-1"],
        ] {
            assert!(Cli::try_parse_from(["sm", "harness"].iter().chain(args)).is_err());
        }
        for args in [
            &["audit", "--file", "audit.jsonl", "--anomaly-threshold", "0"][..],
            &["performance", "--stdin", "--agent-id", "alpha"],
        ] {
            let parsed = Cli::try_parse_from(["sm", "harness"].iter().chain(args)).unwrap();
            assert!(matches!(parsed.command,Some(Command::Harness(c)) if c.offline()));
        }
        let parsed = Cli::try_parse_from([
            "sm",
            "harness",
            "checkpoint",
            "--task-id",
            "id",
            "-w",
            "demo",
        ])
        .unwrap();
        assert!(matches!(parsed.command,Some(Command::Harness(c)) if !c.offline()));
    }
}
