//! Portable, single-executable install. The receipt proves which two names
//! may change in this directory. It never supplies a deletion path.
#[cfg(test)]
mod tests;

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::{Builder, NamedTempFile, TempPath};

use crate::app::{Error, Result};

#[cfg(windows)]
const APP: &str = "SuperMedicine.exe";
#[cfg(not(windows))]
const APP: &str = "supermedicine";
const RECEIPT: &str = ".supermedicine-install.json";
const LOCK: &str = ".supermedicine-install.lock";
const COLLISION: &str = "目标文件未登记、已改变或与安装记录不符，未覆盖已有文件。";
const IO_FAILURE: &str = "无法更新程序文件。请关闭工作台，检查目录权限和可用空间后再试。";
const BAD_PATH: &str = "请选择独立的本地目录，不要使用磁盘根目录、上级路径或链接。";
const RECOVERY: &str =
    "安装未完成，回滚时遇到其他文件变更。请保留目标目录中 .sm-rollback- 开头的备份并检查。";

fn io_error(_: impl std::fmt::Debug) -> Error {
    Error::Invalid(IO_FAILURE)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u8,
    product: String,
    target: PathBuf,
    executable: String,
    version: String,
    sha256: String,
}

impl Receipt {
    fn new(target: &Path, sha256: String) -> Self {
        Self {
            schema: 1,
            product: "supermedicine-native".into(),
            target: target.into(),
            executable: APP.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            sha256,
        }
    }
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn inspect(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if is_link(&m) => Err(Error::Invalid(BAD_PATH)),
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(e)),
    }
}

#[cfg(windows)]
fn check_windows_path(path: &Path) -> Result<()> {
    use std::path::Prefix;
    for component in path.components() {
        match component {
            Component::Prefix(prefix)
                if !path.is_absolute()
                    || !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
            {
                return Err(Error::Invalid(BAD_PATH));
            }
            Component::Normal(name) => {
                let name = name.to_str().ok_or(Error::Invalid(BAD_PATH))?;
                let stem = name
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .trim_end()
                    .to_ascii_uppercase();
                let device = matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                ) || stem
                    .strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT"))
                    .is_some_and(|s| s.chars().count() == 1 && "123456789¹²³".contains(s));
                if device
                    || name.ends_with([' ', '.'])
                    || name
                        .chars()
                        .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
                {
                    return Err(Error::Invalid(BAD_PATH));
                }
            }
            _ => (),
        }
    }
    Ok(())
}

fn directory(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(Error::Invalid(BAD_PATH));
    }
    // Win32 absolute-path expansion can silently strip trailing dots or
    // spaces. Validate the caller's spelling before this normalization.
    #[cfg(windows)]
    check_windows_path(path)?;
    let absolute = std::path::absolute(path).map_err(io_error)?;
    if absolute.parent().is_none() || absolute.file_name().is_none() {
        return Err(Error::Invalid(BAD_PATH));
    }
    #[cfg(windows)]
    check_windows_path(&absolute)?;
    for ancestor in absolute.ancestors() {
        if inspect(ancestor)?.is_some_and(|m| !m.is_dir()) {
            return Err(Error::Invalid(BAD_PATH));
        }
    }
    if inspect(&absolute)?.is_some() {
        absolute.canonicalize().map_err(io_error)
    } else {
        Ok(absolute)
    }
}

fn hash(path: &Path) -> Result<String> {
    if !inspect(path)?.is_some_and(|m| m.is_file() && m.len() > 0) {
        return Err(Error::Invalid(COLLISION));
    }
    let mut reader = File::open(path).map_err(io_error)?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer).map_err(io_error)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(crate::checksum::hex(&digest.finalize()))
}

/// Compare with the canonical target even while checking a backup. A copied
/// receipt never establishes ownership in an unrelated folder.
fn inventory(folder: &Path, target: &Path) -> Result<Option<Receipt>> {
    let application = folder.join(APP);
    let receipt = folder.join(RECEIPT);
    match (inspect(&application)?, inspect(&receipt)?) {
        (None, None) => return Ok(None),
        (Some(a), Some(r)) if a.is_file() && r.is_file() && (1..=16384).contains(&r.len()) => (),
        _ => return Err(Error::Invalid(COLLISION)),
    }
    let file = File::open(receipt).map_err(io_error)?;
    let current: Receipt =
        serde_json::from_reader(file.take(16385)).map_err(|_| Error::Invalid(COLLISION))?;
    if current.target != target
        || current.schema != 1
        || current.product != "supermedicine-native"
        || current.executable != APP
        || current.version.trim().is_empty()
        || current.sha256 != hash(&application)?
    {
        return Err(Error::Invalid(COLLISION));
    }
    Ok(Some(current))
}

/// The acquisition is atomic, even for a destination without a receipt.
/// Never reuse an unrecognized or interrupted operation's lock directory.
struct Guard(PathBuf);
impl Guard {
    fn acquire(root: &Path) -> Result<Self> {
        let lock = root.join(LOCK);
        fs::create_dir(&lock).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => Error::Busy,
            _ => io_error(e),
        })?;
        Ok(Self(lock))
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

struct Staged {
    application: TempPath,
    receipt: TempPath,
    expected: Receipt,
}

fn stage(root: &Path, source: &Path, expected: Receipt) -> Result<Staged> {
    let mut app = NamedTempFile::new_in(root).map_err(io_error)?;
    io::copy(&mut File::open(source).map_err(io_error)?, &mut app).map_err(io_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        app.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))
            .map_err(io_error)?;
    }
    app.as_file().sync_all().map_err(io_error)?;
    if hash(app.path())? != expected.sha256 {
        return Err(Error::Invalid("源程序在复制期间发生变化，请重新安装。"));
    }
    let mut record = NamedTempFile::new_in(root).map_err(io_error)?;
    serde_json::to_writer_pretty(&mut record, &expected).map_err(io_error)?;
    record.write_all(b"\n").map_err(io_error)?;
    record.as_file().sync_all().map_err(io_error)?;
    Ok(Staged {
        application: app.into_temp_path(),
        receipt: record.into_temp_path(),
        expected,
    })
}

/// A competing creator wins. Never remove a backup from disk if restoration
/// cannot safely acquire the destination.
fn restore(from: &Path, to: &Path) -> Result<()> {
    let mut backup = TempPath::try_from_path(from).map_err(io_error)?;
    backup.disable_cleanup(true);
    backup.persist_noclobber(to).map_err(io_error)
}

// TempDir::close recursively removes *everything*, including unexpected files
// introduced by another process. Only discard the two verified old names.
fn clean_backup(folder: &Path, target: &Path, saved: Option<&Receipt>) -> Result<()> {
    if !inspect(folder)?.is_some_and(|m| m.is_dir()) || inventory(folder, target)?.as_ref() != saved
    {
        return Err(Error::Invalid(RECOVERY));
    }
    for entry in fs::read_dir(folder).map_err(io_error)? {
        let name = entry.map_err(io_error)?.file_name();
        if saved.is_none() || (name != APP && name != RECEIPT) {
            return Err(Error::Invalid(RECOVERY));
        }
    }
    if saved.is_some() {
        fs::remove_file(folder.join(APP)).map_err(io_error)?;
        fs::remove_file(folder.join(RECEIPT)).map_err(io_error)?;
    }
    fs::remove_dir(folder).map_err(io_error)
}

fn replace(root: &Path, before: Option<&Receipt>, staged: Option<Staged>) -> Result<bool> {
    let mut backup = Builder::new()
        .prefix(".sm-rollback-")
        .tempdir_in(root)
        .map_err(io_error)?;
    backup.disable_cleanup(true);
    let mut saved = Vec::new();
    let mut published = Vec::new();
    let expected = staged.as_ref().map(|s| s.expected.clone());
    let operation = (|| -> Result<()> {
        if inventory(root, root)?.as_ref() != before {
            return Err(Error::Invalid(COLLISION));
        }
        if before.is_some() {
            for name in [APP, RECEIPT] {
                let destination = backup.path().join(name);
                if inspect(&destination)?.is_some() {
                    return Err(Error::Invalid(COLLISION));
                }
                fs::rename(root.join(name), destination).map_err(io_error)?;
                saved.push(name);
            }
            if inventory(backup.path(), root)?.as_ref() != before {
                return Err(Error::Invalid(COLLISION));
            }
        }
        if let Some(next) = staged {
            for (file, name) in [(next.application, APP), (next.receipt, RECEIPT)] {
                let digest = hash(&file)?;
                file.persist_noclobber(root.join(name)).map_err(io_error)?;
                published.push((name, digest));
            }
        }
        if inventory(root, root)? != expected {
            return Err(Error::Invalid(COLLISION));
        }
        Ok(())
    })();
    if let Err(error) = operation {
        let mut restored = true;
        let changed = !saved.is_empty() || !published.is_empty();
        for (name, digest) in published.into_iter().rev() {
            let target = root.join(name);
            if hash(&target).ok().as_ref() != Some(&digest) || fs::remove_file(target).is_err() {
                restored = false;
            }
        }
        for name in saved.into_iter().rev() {
            if restore(&backup.path().join(name), &root.join(name)).is_err() {
                restored = false;
            }
        }
        if !restored
            || (changed
                && !matches!(inventory(root, root), Ok(ref actual) if actual.as_ref() == before))
            || clean_backup(backup.path(), root, None).is_err()
        {
            return Err(Error::Invalid(RECOVERY));
        }
        return Err(error);
    }
    Ok(clean_backup(backup.path(), root, before).is_err())
}

fn report(action: &str, dry_run: bool, cleanup_pending: bool) -> Value {
    json!({
        "action":action,"dry_run":dry_run,"files":[APP,RECEIPT],
        "preserve_user_data":true,"cleanup_pending":cleanup_pending,
        "warning":if cleanup_pending {Some("程序文件已切换，旧备份仍被占用，请关闭程序后核对 .sm-rollback- 目录。")} else {None}
    })
}

pub fn install(target: &Path, source: &Path, dry_run: bool) -> Result<Value> {
    let root = directory(target)?;
    let sha256 = hash(source)?;
    let before = inventory(&root, &root)?;
    let action = match &before {
        Some(r) if r.sha256 == sha256 && r.version == env!("CARGO_PKG_VERSION") => "unchanged",
        Some(_) => "update",
        None => "install",
    };
    if dry_run || action == "unchanged" {
        return Ok(report(action, dry_run, false));
    }
    fs::create_dir_all(&root).map_err(io_error)?;
    let root = directory(&root)?;
    let _guard = Guard::acquire(&root)?;
    let next = stage(&root, source, Receipt::new(&root, sha256))?;
    let pending = replace(&root, before.as_ref(), Some(next))?;
    Ok(report(action, false, pending))
}

pub fn uninstall(target: &Path, confirm: bool, dry_run: bool) -> Result<Value> {
    let root = directory(target)?;
    let before =
        inventory(&root, &root)?.ok_or(Error::Invalid("目标目录中没有已登记的原生程序。"))?;
    if dry_run {
        return Ok(report("uninstall", true, false));
    }
    if !confirm {
        return Err(Error::Invalid(
            "请先用 --dry-run 预览，再用 --confirm 确认卸载。",
        ));
    }
    #[cfg(windows)]
    if std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(io_error)?
        == root.join(APP)
    {
        return Err(Error::Invalid(
            "请关闭已安装的程序，并从目标目录外的副本执行卸载。",
        ));
    }
    let _guard = Guard::acquire(&root)?;
    let pending = replace(&root, Some(&before), None)?;
    Ok(report("uninstall", false, pending))
}
