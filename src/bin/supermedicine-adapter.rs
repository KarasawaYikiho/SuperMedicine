//! Single-request adapter protocol. Parameters travel on stdin.
use clap::Parser;
use std::{io::Write, process::ExitCode};
use supermedicine::adapters;

#[derive(Parser)]
#[command(name = "supermedicine-adapter", version)]
struct Cli {
    #[command(flatten)]
    options: adapters::Options,
}

fn main() -> ExitCode {
    let reply = match Cli::try_parse() {
        Ok(cli) => adapters::run(cli.options),
        Err(error) if !error.use_stderr() => {
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
        Err(_) => {
            let _ = writeln!(
                std::io::stderr().lock(),
                "[ERROR]ADAPTER_INVALID_ARGUMENT: 参数有误，请使用 --help 查看用法。"
            );
            return ExitCode::from(2);
        }
    };
    if writeln!(std::io::stdout().lock(), "{reply}").is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
