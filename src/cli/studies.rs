use super::{Error, Library, Result, Subcommand, parse, print_data};
use serde::de::DeserializeOwned;
use supermedicine::{
    records,
    studies::{Action, Changes, Config, Start},
};

#[derive(Subcommand)]
pub(super) enum Commands {
    /// 分页查看命名表单及当前会话
    List {
        /// 跳过指定数量的记录
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// 查看表单类型和配置版本，不调用模型
    Context {
        /// 要查看的模板或配置 ID
        #[arg(long)]
        protocol: Option<String>,
    },
    /// 将已有表单保存为命名配置。未传 --config-json 时从标准输入读取
    AddConfig {
        /// JSON 对象，含 id、title 和 template
        #[arg(long)]
        config_json: Option<String>,
        /// 替换已有配置，必须指定原版本
        #[arg(long, requires = "version_number")]
        overwrite: bool,
        /// 被替换配置的当前修订号
        #[arg(long = "revision", requires = "overwrite")]
        version_number: Option<i64>,
    },
    /// 以模板或配置编号创建草稿，可复制已有记录
    Start {
        /// 模板或命名配置的 ID
        #[arg(long)]
        protocol: String,
        /// 为新草稿指定会话 ID
        #[arg(long)]
        session_id: Option<String>,
        /// 所用命名配置的版本号
        #[arg(long)]
        config_version: Option<i64>,
        /// 要复制的实验记录 ID
        #[arg(long, requires = "record_revision")]
        record_id: Option<String>,
        /// 要复制的记录修订号
        #[arg(long, requires = "record_id")]
        record_revision: Option<i64>,
        /// 可多次指定本工作区的文献 ID
        #[arg(long = "paper-id")]
        paper_ids: Vec<String>,
    },
    /// 按会话编号查看当前或指定修订版，export 别名输出同一份完整 JSON
    #[command(visible_alias = "export")]
    Show {
        /// 实验会话编号
        #[arg(long)]
        session_file: String,
        /// 要查看的修订号，省略时显示最新版本
        #[arg(long)]
        revision: Option<i64>,
    },
    /// 提交草稿或复核意见。未传 --input-json 时从标准输入读取
    Submit {
        /// 实验会话编号
        #[arg(long)]
        session_file: String,
        /// 当前草稿的修订号
        #[arg(long)]
        revision: i64,
        /// 本次保存草稿、提交复核、退回或归档
        #[arg(long,value_parser=["draft","review","return","archive"])]
        step: String,
        /// 草稿可传 title、fields、paper_ids，复核需传 reviewer 和 review
        #[arg(long)]
        input_json: Option<String>,
    },
}

fn read<T: DeserializeOwned>(text: Option<String>) -> Result<T> {
    match text {
        Some(s) if s.len() <= 128 * 1024 => {
            serde_json::from_str(&s).map_err(|_| Error::Invalid("请检查表单 JSON 的字段和类型。"))
        }
        Some(_) => Err(Error::Invalid("表单 JSON 过长。")),
        None => parse(),
    }
}
pub(super) fn execute(lib: &Library, ws: &str, cmd: Commands) -> Result<()> {
    match cmd {
        Commands::List { offset } => print_data(lib.study_sessions(ws, offset)?),
        Commands::Context { protocol: Some(id) } => print_data(lib.study_context(ws, &id)?),
        Commands::Context { protocol: None } => print_data(records::catalog()),
        Commands::AddConfig {
            config_json,
            version_number,
            ..
        } => print_data(lib.study_config(ws, read::<Config>(config_json)?, version_number)?),
        Commands::Start {
            protocol,
            session_id,
            config_version,
            record_id,
            record_revision,
            paper_ids,
        } => print_data(lib.study_start(
            ws,
            Start {
                protocol,
                session_id,
                config_version,
                record_id,
                record_revision,
                paper_ids,
                data: None,
            },
        )?),
        Commands::Show {
            session_file,
            revision,
        } => print_data(lib.study_session(ws, &session_file, revision)?),
        Commands::Submit {
            session_file,
            revision,
            step,
            input_json,
        } => print_data(lib.study_submit(
            ws,
            &session_file,
            revision,
            Action::parse(&step)?,
            read::<Changes>(input_json)?,
        )?),
    }
}
#[cfg(test)]
mod tests {
    use super::super::Cli;
    use clap::Parser;
    #[test]
    fn session_updates_require_a_revision_and_never_accept_calculation_flags() {
        let head = ["supermedicine", "-w", "w", "experiment"];
        let accepts = |args: &[&str]| {
            Cli::try_parse_from(head.into_iter().chain(args.iter().copied())).is_ok()
        };
        assert!(!accepts(&["add-config", "--overwrite"]));
        assert!(!accepts(&["add-config", "--revision", "2"]));
        assert!(accepts(&["add-config", "--revision", "2", "--overwrite"]));
        assert!(!accepts(&[
            "submit",
            "--session-file",
            "s",
            "--step",
            "review"
        ]));
        assert!(!accepts(&[
            "submit",
            "--session-file",
            "s",
            "--step",
            "review",
            "--revision",
            "1",
            "--calculate"
        ]));
        assert!(accepts(&[
            "submit",
            "--session-file",
            "s",
            "--step",
            "review",
            "--revision",
            "1"
        ]));
        assert!(accepts(&[
            "export",
            "--session-file",
            "s",
            "--revision",
            "1"
        ]));
    }
}
