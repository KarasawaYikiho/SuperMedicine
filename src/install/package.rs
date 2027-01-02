//! Installation from a release directory. Only the two fixed application
//! names are sources. No scripts, manifests or executable paths are loaded
//! from an existing installation.
use super::{APP, GUI, Plan, RECEIPT, directory, installation, io_error, uninstall};
use crate::app::{Error, Result};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub fn install_package(target: &Path, release: &Path, dry_run: bool) -> Result<Value> {
    package_plan(target, release)?.execute(true, dry_run)
}

pub fn package_plan(target: &Path, release: &Path) -> Result<Plan> {
    let release = directory(release)?;
    let destination = directory(target)?;
    if destination == release {
        return Err(Error::Invalid("安装位置须与解压目录分开。"));
    }
    let cli = release.join(APP);
    let gui = release.join(GUI);
    if super::inspect(&cli)?.is_none() || super::inspect(&gui)?.is_none() {
        return Err(Error::Invalid(
            "安装包不完整。请完整解压后，从包含命令行程序和图形工作台的目录运行安装器。",
        ));
    }
    installation(target, &cli, Some(&gui))
}

/// No GUI, user settings, installed binaries or external commands are needed.
pub fn self_test() -> Result<Value> {
    let temp = tempfile::tempdir().map_err(io_error)?;
    let release = temp.path().join("release");
    let target = temp.path().join("自测目录");
    fs::create_dir(&release).map_err(io_error)?;
    fs::write(release.join(APP), b"fixture cli").map_err(io_error)?;
    fs::write(release.join(GUI), b"fixture gui").map_err(io_error)?;
    let failed = || Error::Invalid("安装器自检失败。");
    if install_package(&target, &release, true)?["action"] != "install" || target.exists() {
        return Err(failed());
    }
    if install_package(&target, &release, false)?["cleanup_pending"] != false
        || install_package(&target, &release, false)?["action"] != "unchanged"
    {
        return Err(failed());
    }
    let keep = target.join("research.txt");
    fs::write(&keep, b"preserved").map_err(io_error)?;
    fs::write(release.join(GUI), b"updated gui").map_err(io_error)?;
    if install_package(&target, &release, false)?["action"] != "update"
        || fs::read(target.join(GUI)).map_err(io_error)? != b"updated gui"
        || uninstall(&target, false, false).is_ok()
        || uninstall(&target, false, true)?["dry_run"] != true
        || uninstall(&target, true, false)?["cleanup_pending"] != false
        || [APP, GUI, RECEIPT]
            .iter()
            .any(|name| target.join(name).exists())
        || fs::read(keep).map_err(io_error)? != b"preserved"
    {
        return Err(failed());
    }
    temp.close().map_err(io_error)?;
    Ok(
        json!({"ok":true,"isolated":true,"checks":["preview","install","unchanged","update","uninstall","preserve_user_data"]}),
    )
}
