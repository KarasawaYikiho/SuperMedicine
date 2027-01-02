//! These commands run before App::open_user so a missing database can never
//! be filled in by the normal startup path while examining a copy.
use super::{Error, Library, Result, Subcommand, print_outcome};
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub(super) enum Commands {
    /// 关闭应用后，备份全部工作区，移除模型密钥与本机目录授权
    Create {
        /// 尚不存在的备份目录，父目录须已存在
        destination: PathBuf,
        /// 确认备份所有工作区和两库中的共享记录
        #[arg(long, required = true)]
        confirm: bool,
    },
    /// 核验两份数据库和校验清单，可与原设备提供的摘要比对
    Verify {
        /// 含两份数据库和 manifest.json 的备份目录
        source: PathBuf,
        /// 在原设备创建备份时记录的 manifest_sha256
        #[arg(long, value_parser = digest)]
        sha256: Option<String>,
    },
    /// 恢复到 --data-dir 指定的新目录，保留原始备份和现有数据
    Restore {
        /// 需要完整恢复的备份目录
        source: PathBuf,
        /// 创建备份时记录的 manifest_sha256
        #[arg(long, value_parser = digest)]
        sha256: String,
        /// 确认恢复所有工作区，暂不切换数据目录
        #[arg(long, required = true)]
        confirm: bool,
    },
}

fn digest(input: &str) -> std::result::Result<String, &'static str> {
    if input.len() != 64 || !input.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("请填写 64 位十六进制清单摘要。");
    }
    Ok(input.to_ascii_lowercase())
}

pub(super) fn require_all_workspaces(workspace: Option<&str>) -> Result<()> {
    if workspace.is_some() {
        return Err(Error::Invalid(
            "此操作涵盖全部工作区。请核对数据目录并移除 --workspace。",
        ));
    }
    Ok(())
}

pub(super) fn explicit_root(root: Option<&Path>) -> Result<&Path> {
    root.filter(|p| !p.as_os_str().is_empty())
        .ok_or(Error::Invalid("请用 --data-dir 明确指定数据目录。"))
}

pub(super) fn run(cmd: Commands, root: Option<&Path>) -> Result<()> {
    let report = match cmd {
        Commands::Create {
            destination,
            confirm,
        } => Library::backup_native_data(explicit_root(root)?, &destination, confirm)
            .map_err(Error::Invalid)?,
        Commands::Verify { source, sha256 } => {
            if root.is_some() {
                return Err(Error::Invalid(
                    "校验备份只需指定备份目录，请移除 --data-dir。",
                ));
            }
            Library::verify_native_backup(&source, sha256.as_deref()).map_err(Error::Invalid)?
        }
        Commands::Restore {
            source,
            sha256,
            confirm,
        } => Library::restore_native_backup(&source, explicit_root(root)?, &sha256, confirm)
            .map_err(Error::Invalid)?,
    };
    print_outcome(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Cli;
    use clap::Parser;

    #[test]
    fn writes_require_explicit_confirmation_and_restore_also_pins_a_receipt() {
        let valid = "AC".repeat(32);
        let parse = |args: &[&str]| {
            Cli::try_parse_from(["sm", "backup"].into_iter().chain(args.iter().copied()))
        };
        assert!(parse(&["create", "new"]).is_err());
        assert!(parse(&["create", "new", "--confirm"]).is_ok());
        assert!(parse(&["verify", "source"]).is_ok());
        assert!(parse(&["verify", "source", "--sha256", "bad"]).is_err());
        assert!(parse(&["restore", "source", "--confirm"]).is_err());
        assert!(parse(&["restore", "source", "--sha256", &valid]).is_err());
        assert!(parse(&["restore", "source", "--sha256", &valid, "--confirm"]).is_ok());
        assert_eq!(digest(&valid).unwrap(), "ac".repeat(32));
        assert!(explicit_root(None).is_err());
        assert!(explicit_root(Some(Path::new(""))).is_err());
    }
}
