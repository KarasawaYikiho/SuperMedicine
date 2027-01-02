//! Windowed entry point. Self-test deliberately runs before opening user data.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[path = "../pdf/entry.rs"]
mod pdf_entry;

#[path = "../cli/help.rs"]
mod help;

use clap::Parser;
use std::{io::Write, path::PathBuf, process::ExitCode, time::Duration};
use supermedicine::{
    app::{self, App, Error, Result},
    desktop,
};

#[derive(Parser)]
#[command(
    name = "SuperMedicineGUI",
    version,
    about = "打开 SuperMedicine 桌面工作台"
)]
struct Options {
    /// 在临时目录检查应用，不打开图形窗口。
    #[arg(long)]
    self_test: bool,
    /// 数据目录，优先于 SM_DATA_DIR
    #[arg(long)]
    data_dir: Option<PathBuf>,
}

fn run(options: Options) -> Result<()> {
    if options.self_test {
        let report = app::self_test()?;
        let _ = writeln!(std::io::stdout().lock(), "{report}");
        return Ok(());
    }
    let (app, _) = App::open_user(options.data_dir)?;
    let runtime = tokio::runtime::Runtime::new().map_err(|_| Error::Internal)?;
    let result = desktop::run(app, &runtime);
    runtime.shutdown_timeout(Duration::from_secs(3));
    result
}

fn main() -> ExitCode {
    if let Some(status) = pdf_entry::dispatch() {
        return status;
    }
    let options = match Options::try_parse() {
        Ok(options) => options,
        Err(error) if help::print_requested(&error) => return ExitCode::SUCCESS,
        Err(_) => {
            let _ = writeln!(
                std::io::stderr().lock(),
                "[ERROR]GUI_INVALID_ARGUMENT: 参数有误，请使用 --help 查看用法。"
            );
            return ExitCode::from(2);
        }
    };
    let testing = options.self_test;
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if testing {
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "[ERROR]GUI_SELF_TEST_FAILED: {error}"
                );
            } else {
                desktop::report_failure(&error.to_string());
            }
            ExitCode::FAILURE
        }
    }
}

#[test]
fn commands_and_options_have_localized_help() {
    help::check_help_tree::<Options>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_requires_no_arguments_and_self_test_bypasses_data_directory() {
        assert!(!Options::try_parse_from(["gui"]).unwrap().self_test);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("private");
        let options =
            Options::try_parse_from(["gui", "--self-test", "--data-dir", path.to_str().unwrap()])
                .unwrap();
        run(options).unwrap();
        assert!(!path.exists());
        assert!(Options::try_parse_from(["gui", "--uninstall"]).is_err());
    }
}
