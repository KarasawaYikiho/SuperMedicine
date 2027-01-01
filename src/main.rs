mod cli;

use std::process::ExitCode;

fn main() -> ExitCode {
    match cli::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if std::env::args_os().len() == 1
                || std::env::args_os().nth(1).is_some_and(|a| a == "desktop")
            {
                supermedicine::desktop::report_failure(&error.to_string());
            } else {
                eprintln!("[ERROR]CLI_COMMAND_FAILED: {error}");
            }
            ExitCode::FAILURE
        }
    }
}
