//! Local file selection and script execution stay outside the browser process.
use super::{App, Error, Result, Subcommand, parse, print_data};
use std::path::PathBuf;
use supermedicine::external;

#[derive(clap::Args)]
pub(super) struct Selection {
    /// 脚本语言，使用 python 或 r
    language: String,
    /// 已导入的工具 ID
    id: String,
    /// 当前工具的内容摘要，见 external show
    #[arg(long)]
    digest: String,
    /// 当前修订号，见 external show
    #[arg(long)]
    revision: String,
}

impl Selection {
    fn expected(&self) -> external::Expected<'_> {
        external::Expected {
            digest: &self.digest,
            revision: &self.revision,
        }
    }

    fn set_enabled(self, app: &App, ws: &str, enabled: bool) -> Result<serde_json::Value> {
        external::set_enabled(
            &app.library,
            ws,
            &self.language,
            &self.id,
            self.expected(),
            enabled,
        )
    }
}

#[derive(Subcommand)]
pub(super) enum Commands {
    /// 只读核对 tool.yaml 和脚本，列出依赖与内容摘要
    Inspect {
        /// 包含 tool.yaml 和入口脚本的目录
        folder: PathBuf,
    },
    /// 导入已核对的清单与入口脚本，使用 inspect 给出的 digest
    Import {
        /// 已核对的工具目录
        folder: PathBuf,
        /// 由 external inspect 返回的内容摘要
        #[arg(long)]
        digest: String,
    },
    /// 列出当前工作区导入的快照
    List {
        /// 只列出指定语言的工具
        #[arg(long, value_parser = ["python", "r"], ignore_case = true)]
        language: Option<String>,
    },
    /// 查看已导入工具的参数与依赖
    Show {
        /// 脚本语言，使用 python 或 r
        language: String,
        /// 已导入的工具 ID
        id: String,
    },
    /// 停用当前工具并撤销旧确认，已开始的任务继续使用原快照
    Disable(Selection),
    /// 重新启用工具，运行前需要重新预检
    Enable(Selection),
    /// 用已核对的新清单和脚本替换同一工具，保留启停状态
    Replace {
        /// 脚本语言，使用 python 或 r
        language: String,
        /// 已导入的工具 ID
        id: String,
        /// 包含新清单和脚本的目录
        folder: PathBuf,
        /// 新目录的内容摘要，见 external inspect
        #[arg(long)]
        digest: String,
        /// 已导入工具的内容摘要，见 external show
        #[arg(long)]
        expected_digest: String,
        /// 已导入工具的修订号，见 external show
        #[arg(long)]
        revision: String,
    },
    /// 从标准输入读取 JSON，检查运行条件并生成本次调用的确认值
    Prepare {
        /// 脚本语言，使用 python 或 r
        language: String,
        /// 已导入的工具 ID
        id: String,
    },
    /// 以当前用户权限运行受信任的脚本，输入须与预检一致
    Run {
        /// 脚本语言，使用 python 或 r
        language: String,
        /// 已导入的工具 ID
        id: String,
        /// 由 external prepare 返回的本次调用确认值
        #[arg(long)]
        approval: String,
        /// 确认允许脚本以当前用户权限执行
        #[arg(long, required = true)]
        allow_user_code: bool,
    },
    /// 移除当前工作区中的快照，保留原文件
    Remove(Selection),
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
        Commands::Disable(selection) => selection.set_enabled(app, ws, false)?,
        Commands::Enable(selection) => selection.set_enabled(app, ws, true)?,
        Commands::Replace {
            language,
            id,
            folder,
            digest,
            expected_digest,
            revision,
        } => external::replace(
            lib,
            ws,
            &language,
            &id,
            external::Expected {
                digest: &expected_digest,
                revision: &revision,
            },
            &folder,
            &digest,
        )?,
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
        Commands::Remove(selection) => external::remove(
            lib,
            ws,
            &selection.language,
            &selection.id,
            selection.expected(),
        )?,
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
    fn changes_require_both_current_pins_and_a_separate_replacement_digest() {
        for action in ["enable", "disable", "replace", "remove"] {
            let mut args = vec![
                "supermedicine",
                "-w",
                "study",
                "external",
                action,
                "python",
                "chart",
            ];
            if action == "replace" {
                args.push("folder");
            }
            let hash = ["--digest", "inspected"];
            let revision = ["--revision", "current"];
            assert!(Cli::try_parse_from(args.iter().copied().chain(hash)).is_err());
            assert!(Cli::try_parse_from(args.iter().copied().chain(revision)).is_err());
            args.extend(hash);
            args.extend(revision);
            if action == "replace" {
                assert!(Cli::try_parse_from(&args).is_err());
                args.extend(["--expected-digest", "current"]);
            }
            assert!(Cli::try_parse_from(&args).is_ok());
        }
    }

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
