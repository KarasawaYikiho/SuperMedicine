//! Local file selection and script execution stay outside the browser process.
use super::{App, Error, Result, Subcommand, parse, print_data};
use std::path::PathBuf;
use supermedicine::external;

#[derive(Subcommand)]
pub(super) enum Commands {
    /// 只读核对 tool.yaml 和脚本，列出依赖与内容摘要
    Inspect { folder: PathBuf },
    /// 导入已核对的清单与入口脚本，使用 inspect 给出的 digest
    Import {
        folder: PathBuf,
        #[arg(long)]
        digest: String,
    },
    /// 列出当前工作区导入的快照
    List {
        #[arg(long, value_parser = ["python", "r"], ignore_case = true)]
        language: Option<String>,
    },
    /// 查看已导入工具的参数与依赖
    Show { language: String, id: String },
    /// 从标准输入读取 JSON，检查运行条件并生成本次调用的确认值
    Prepare { language: String, id: String },
    /// 以当前用户权限运行受信任的脚本，输入须与预检一致
    Run {
        language: String,
        id: String,
        #[arg(long)]
        approval: String,
        #[arg(long, required = true)]
        allow_user_code: bool,
    },
    /// 移除当前工作区中的快照，保留原文件
    Remove {
        language: String,
        id: String,
        #[arg(long)]
        digest: String,
    },
}

pub(super) async fn execute(app: &App, ws: &str, cmd: Commands) -> Result<()> {
    let lib = &app.library;
    let value = match cmd {
        Commands::Inspect { .. } => {
            unreachable!("read-only inspect is handled before database initialization")
        }
        Commands::Import { folder, digest } => external::import(lib, ws, &folder, &digest)?,
        Commands::List { language } => {
            let mut result = external::list(lib, ws)?;
            if let Some(lang) = language {
                result["tools"]
                    .as_array_mut()
                    .ok_or(Error::Internal)?
                    .retain(|row| {
                        row["language"]
                            .as_str()
                            .is_some_and(|item| item.eq_ignore_ascii_case(&lang))
                    });
            }
            result
        }
        Commands::Show { language, id } => external::show(lib, ws, &language, &id)?,
        Commands::Prepare { language, id } => {
            external::prepare(app, ws, &language, &id, &parse()?)?
        }
        Commands::Run {
            language,
            id,
            approval,
            allow_user_code,
        } => {
            if !allow_user_code {
                return Err(Error::Forbidden);
            }
            external::run(app, ws, &language, &id, &parse()?, &approval).await?
        }
        Commands::Remove {
            language,
            id,
            digest,
        } => external::remove(lib, ws, &language, &id, &digest)?,
    };
    let failed = value["status"] == "failed";
    print_data(value)?;
    if failed {
        Err(Error::Invalid("工具运行失败，请检查参数、依赖和退出码。"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Cli;
    use clap::Parser;

    #[test]
    fn external_execution_needs_both_the_review_token_and_the_explicit_switch() {
        let args = [
            "supermedicine",
            "-w",
            "study",
            "external",
            "run",
            "python",
            "sample",
        ];
        assert!(Cli::try_parse_from(args).is_err());
        assert!(Cli::try_parse_from(args.into_iter().chain(["--approval", "hash"])).is_err());
        assert!(Cli::try_parse_from(args.into_iter().chain(["--allow-user-code"])).is_err());
        assert!(
            Cli::try_parse_from(args.into_iter().chain([
                "--allow-user-code",
                "--approval",
                "hash"
            ]))
            .is_ok()
        );
    }
}
