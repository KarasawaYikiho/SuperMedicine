//! Install or remove the fixed application set from an extracted release.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[path = "../cli/help.rs"]
mod help;

use clap::{Parser, Subcommand};
use serde_json::Value;
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};
use supermedicine::{
    app::{Error, Result},
    install,
};

const TITLE: &str = "SuperMedicine 安装与卸载";

#[derive(Parser)]
#[command(name = "SuperMedicineInstaller", version, about = TITLE, args_conflicts_with_subcommands = true)]
struct Options {
    /// 在临时目录检查安装、更新和卸载，不打开图形界面。
    #[arg(long)]
    self_test: bool,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// 安装到空目录，或更新已登记的程序。
    Install {
        /// 安装目录
        target: PathBuf,
        /// 仅预览安装或更新计划
        #[arg(long)]
        dry_run: bool,
    },
    /// 仅移除已登记的程序和安装记录，保留用户数据。
    Uninstall {
        /// 已登记的安装目录
        target: PathBuf,
        /// 确认移除已登记的程序文件
        #[arg(
            long,
            alias = "yes",
            conflicts_with = "dry_run",
            required_unless_present = "dry_run"
        )]
        confirm: bool,
        /// 仅预览卸载计划
        #[arg(long)]
        dry_run: bool,
    },
}

fn parse(mut args: Vec<OsString>) -> std::result::Result<Options, clap::Error> {
    let legacy = args
        .get(1)
        .is_some_and(|name| name == "--install-dir" || name == "--uninstall-dir");
    if let Some(first) = args.get_mut(1) {
        if first == "--install-dir" {
            *first = "install".into();
        } else if first == "--uninstall-dir" {
            *first = "uninstall".into();
        }
    }
    let options = Options::try_parse_from(args)?;
    if legacy
        && let Some(Action::Install { target, .. } | Action::Uninstall { target, .. }) =
            &options.command
        && !target.is_absolute()
    {
        return Err(clap::Error::raw(
            clap::error::ErrorKind::InvalidValue,
            "请指定绝对路径。",
        ));
    }
    Ok(options)
}

fn install_here(target: &Path) -> Result<install::Plan> {
    let exe = std::env::current_exe().map_err(|_| Error::Internal)?;
    install::package_plan(target, exe.parent().ok_or(Error::Internal)?)
}

fn execute(options: Options) -> Result<Value> {
    match options.command {
        Some(Action::Install { target, dry_run }) => install_here(&target)?.execute(true, dry_run),
        Some(Action::Uninstall {
            target,
            confirm,
            dry_run,
        }) => install::uninstall(&target, confirm, dry_run),
        None if options.self_test => install::self_test(),
        None => Err(Error::Invalid("请指定 install 或 uninstall 和目标目录。")),
    }
}

#[cfg(all(windows, feature = "desktop"))]
fn interactive() -> Result<()> {
    use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    let Some(target) = FileDialog::new()
        .set_title("选择空目录进行安装，或选择已有安装目录进行更新或卸载")
        .pick_folder()
    else {
        return Ok(());
    };
    let dialog = |text: &str| MessageDialog::new().set_title(TITLE).set_description(text);
    let path = target.display();
    let plan = if let Ok(removal) = install::uninstall_plan(&target) {
        match dialog(&format!(
            "已找到 SuperMedicine\n{path}\n\n是　更新工作台\n否　卸载程序\n取消　退出"
        ))
        .set_buttons(MessageButtons::YesNoCancel)
        .show()
        {
            MessageDialogResult::Yes => install_here(&target)?,
            MessageDialogResult::No => removal,
            _ => return Ok(()),
        }
    } else {
        install_here(&target)?
    };
    let remove = plan.action() == "uninstall";
    let prompt = if remove {
        format!(
            "确认卸载以下目录中的 SuperMedicine？\n{path}\n\n仅移除登记的程序文件和安装记录。文献、工作区及设置都会保留。"
        )
    } else {
        match plan.action() {
            "unchanged" => {
                dialog(&format!("程序文件与当前安装包一致，无需更新。\n{path}")).show();
                return Ok(());
            }
            "update" => format!(
                "确认更新以下目录中的工作台？\n{path}\n\n请先关闭工作台。文献、工作区及设置都会保留。"
            ),
            _ => {
                format!("将命令行程序和图形工作台安装到以下目录？\n{path}\n\n用户数据将单独保存。")
            }
        }
    };
    if dialog(&prompt)
        .set_buttons(MessageButtons::OkCancel)
        .set_level(if remove {
            MessageLevel::Warning
        } else {
            MessageLevel::Info
        })
        .show()
        != MessageDialogResult::Ok
    {
        return Ok(());
    }
    let result = plan.execute(true, false)?;
    let outcome = if remove {
        "已卸载程序，用户数据已保留。"
    } else {
        "安装完成。双击目录中的 SuperMedicineGUI.exe 打开工作台。"
    };
    let warning = result["warning"].as_str().unwrap_or_default();
    dialog(&format!("{outcome}\n{path}\n{warning}")).show();
    Ok(())
}

fn report_failure(error: &Error) -> ExitCode {
    let _ = writeln!(
        std::io::stderr().lock(),
        "[ERROR]INSTALLER_ACTION_FAILED: {error}"
    );
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let args = std::env::args_os().collect::<Vec<_>>();
    #[cfg(all(windows, feature = "desktop"))]
    if args.len() == 1 {
        return match interactive() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let status = report_failure(&error);
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title(TITLE)
                    .set_description(error.to_string())
                    .show();
                status
            }
        };
    }
    let options = match parse(args) {
        Ok(options) => options,
        Err(error) if help::print_requested(&error) => return ExitCode::SUCCESS,
        Err(_) => {
            let _ = writeln!(
                std::io::stderr().lock(),
                "[ERROR]INSTALLER_INVALID_ARGUMENT: 参数有误，请使用 --help 查看用法。"
            );
            return ExitCode::from(2);
        }
    };
    match execute(options) {
        Ok(report) => {
            let _ = writeln!(std::io::stdout().lock(), "{report}");
            ExitCode::SUCCESS
        }
        Err(error) => report_failure(&error),
    }
}

#[test]
fn commands_and_options_have_localized_help() {
    help::check_help_tree::<Options>();
}

#[cfg(test)]
mod tests {
    use super::*;
    fn arguments(args: &[&str]) -> std::result::Result<Options, clap::Error> {
        parse(
            std::iter::once("installer")
                .chain(args.iter().copied())
                .map(OsString::from)
                .collect(),
        )
    }
    #[test]
    fn accepts_compatibility_flags_without_enabling_data_removal() {
        let target = std::env::temp_dir().join("临时 目录");
        let target = target.to_str().unwrap();
        assert!(arguments(&["--install-dir", "relative"]).is_err());
        assert!(arguments(&["--uninstall-dir", target]).is_err());
        for command in ["--install-dir", "install"] {
            assert!(matches!(
                arguments(&[command, target, "--dry-run"]).unwrap().command,
                Some(Action::Install { dry_run: true, .. })
            ));
        }
        for command in ["--uninstall-dir", "uninstall"] {
            assert!(matches!(
                arguments(&[command, target, "--yes"]).unwrap().command,
                Some(Action::Uninstall {
                    confirm: true,
                    dry_run: false,
                    ..
                })
            ));
            assert!(arguments(&[command, target, "--confirm", "--dry-run"]).is_err());
            assert!(arguments(&[command, target, "--purge"]).is_err());
            assert!(arguments(&[command, target, "--dry-run"]).is_ok());
        }
        assert!(arguments(&["--self-test", "install", "target"]).is_err());
        assert!(arguments(&["--self-test"]).unwrap().self_test);
    }
}
