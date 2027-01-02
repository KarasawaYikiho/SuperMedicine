//! Offline inspection of explicitly selected SQLite files. No application
//! runtime, native database initialization or configuration is involved.
mod native;
mod schema;
#[cfg(test)]
mod tests;

use super::{Library, source};
use crate::checksum::{hex, sha256};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, &'static str>;
const LIMIT: u64 = 64 * 1024 * 1024;
const INVALID: &str = "请指定旧项目目录或普通的 data.db 文件，不可使用链接、设备路径或父目录跳转。";
const CHANGED: &str = "读取期间旧库发生变化或读取不完整。请关闭旧版程序后重试，未发布副本。";
const FAILED: &str = "备份失败。请检查剩余空间、目录权限及新文件名，已有文件不会被覆盖。";
const SIDECARS: &str = "检测到 SQLite 旁路文件。请正常关闭旧版程序并保留整个目录，包括 WAL、SHM 或回滚日志，不要单独删除它们。";
const SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

fn absolute(path: &Path) -> Result<PathBuf> {
    for part in path.components() {
        if matches!(part, Component::ParentDir) {
            return Err(INVALID);
        }
        #[cfg(windows)]
        if let Component::Normal(name) = part {
            let name = name.to_string_lossy();
            let stem = name
                .split('.')
                .next()
                .unwrap_or("")
                .trim_end()
                .to_ascii_uppercase();
            if name.ends_with([' ', '.'])
                || matches!(
                    stem.as_str(),
                    "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
                )
                || ["COM", "LPT"].into_iter().any(|p| {
                    stem.strip_prefix(p)
                        .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
                })
            {
                return Err(INVALID);
            }
        }
    }
    source::absolute(path).map_err(|_| INVALID)
}

fn check_neighbors(path: &Path) -> Result<()> {
    let name = path
        .file_name()
        .ok_or(INVALID)?
        .to_string_lossy()
        .to_ascii_lowercase();
    for suffix in SUFFIXES {
        if name.ends_with(suffix) {
            return Err(INVALID);
        }
        let mut neighbor = path.as_os_str().to_owned();
        neighbor.push(suffix);
        if source::exists(Path::new(&neighbor)).map_err(|_| INVALID)? {
            return Err(SIDECARS);
        }
    }
    Ok(())
}

fn locate(input: &Path) -> Result<PathBuf> {
    let path = absolute(input)?;
    if let Some(parent) = path.parent()
        && !source::directory(parent).map_err(|_| INVALID)?
    {
        return Err(INVALID);
    }
    let meta = fs::symlink_metadata(&path).map_err(|_| INVALID)?;
    if meta.is_file() {
        return Ok(path);
    }
    if !source::directory(&path).map_err(|_| INVALID)? {
        return Err(INVALID);
    }
    // Never read SM_CONFIG or search ancestors. A relocated configuration
    // directory may itself contain data.db rather than .supermedicine/data.db.
    let local = path.join("data.db");
    let project = path.join(".supermedicine");
    let nested = project.join("data.db");
    let has_nested = source::directory(&project).map_err(|_| INVALID)?
        && source::exists(&nested).map_err(|_| INVALID)?;
    match (source::exists(&local).map_err(|_| INVALID)?, has_nested) {
        (true, false) => Ok(local),
        (false, true) => Ok(nested),
        (true, true) => Err("指定目录包含两个候选旧库，请明确指定要检查的 data.db 文件。"),
        (false, false) => {
            Err("指定目录内未发现旧库。若使用自定义配置，请指定其同目录下的 data.db 文件。")
        }
    }
}

fn open(path: &Path) -> Result<File> {
    if !source::directory(path.parent().ok_or(INVALID)?).map_err(|_| INVALID)? {
        return Err(INVALID);
    }
    check_neighbors(path)?;
    let file = source::checked_file(path).map_err(|_| INVALID)?;
    // Recheck the full name, including the long spelling of an 8.3 alias.
    check_neighbors(&fs::canonicalize(path).map_err(|_| INVALID)?)?;
    Ok(file)
}

fn identity(file: &File) -> Result<(u64, u64)> {
    #[cfg(windows)]
    {
        let info = winapi_util::file::information(file).map_err(|_| CHANGED)?;
        Ok((info.volume_serial_number(), info.file_index()))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata().map_err(|_| CHANGED)?;
        Ok((meta.dev(), meta.ino()))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Err(INVALID)
    }
}

fn destination(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    let parent = path.parent().ok_or(FAILED)?;
    if !source::directory(parent).map_err(|_| FAILED)?
        || source::exists(&path).map_err(|_| FAILED)?
    {
        return Err(FAILED);
    }
    check_neighbors(&path)?;
    Ok(fs::canonicalize(parent)
        .map_err(|_| FAILED)?
        .join(path.file_name().ok_or(FAILED)?))
}

#[derive(Clone, Copy)]
enum State {
    Checked,
    TooLarge,
    Truncated,
    Damaged,
    Other,
}
impl State {
    fn outcome(self) -> (&'static str, &'static str) {
        match self {
            Self::Checked => ("checked", "旧库结构和 SQLite 完整性检查通过。"),
            Self::TooLarge => ("too_large", "文件超过 64 MiB，已跳过完整性检查。"),
            Self::Truncated => ("truncated", "文件疑似被截断，请核对原件大小。"),
            Self::Damaged => ("damaged", "旧库未通过完整性检查，请核对原件。"),
            Self::Other => (
                "unsupported_schema",
                "无法确认这是受支持的旧版资料库，请核对来源。",
            ),
        }
    }
}

fn header(file: &mut File, len: u64) -> Result<State> {
    let mut header = [0; 100];
    if len < 16
        || file.read_exact(&mut header[..16]).is_err()
        || &header[..16] != b"SQLite format 3\0"
    {
        return Err("文件为空、标头不完整或不是 SQLite 数据库，未创建副本。");
    }
    if len < 100 {
        return Ok(State::Truncated);
    }
    file.read_exact(&mut header[16..]).map_err(|_| CHANGED)?;
    // The old runtime left application_id at its SQLite default. Do not
    // offer raw copies of another database, including a native data store.
    if header[68..72] != [0; 4] {
        return Ok(State::Other);
    }
    Ok(layout(&header, len, LIMIT))
}

fn layout(header: &[u8; 100], len: u64, limit: u64) -> State {
    let page = match u16::from_be_bytes([header[16], header[17]]) {
        1 => 65536,
        n if n >= 512 && n.is_power_of_two() => u64::from(n),
        _ => return State::Damaged,
    };
    if !matches!(&header[18..20], [1, 1] | [2, 2]) {
        return State::Damaged;
    }
    let count = u64::from(u32::from_be_bytes(header[28..32].try_into().unwrap()));
    if !len.is_multiple_of(page) || (header[24..28] == header[92..96] && count * page > len) {
        return State::Truncated;
    }
    if header[24..28] == header[92..96] && count != 0 && count * page != len {
        return State::Damaged;
    }
    if len > limit {
        return State::TooLarge;
    }
    State::Checked
}

// The declared size is an exact boundary. A short read, a growing file or
// changed bytes cannot be mistaken for a complete copy.
fn transfer(file: &mut File, len: u64, mut output: impl Write) -> Result<String> {
    file.rewind().map_err(|_| CHANGED)?;
    let mut hash = Sha256::new();
    let mut left = len;
    let mut buf = [0u8; 64 * 1024];
    while left != 0 {
        let chunk = &mut buf[..left.min(64 * 1024) as usize];
        file.read_exact(chunk).map_err(|_| CHANGED)?;
        output.write_all(chunk).map_err(|_| FAILED)?;
        hash.update(&*chunk);
        left -= chunk.len() as u64;
    }
    if file.read(&mut buf[..1]).map_err(|_| CHANGED)? != 0 {
        return Err(CHANGED);
    }
    Ok(hex(&hash.finalize()))
}

fn unchanged(path: &Path, input: &File, len: u64, hash: &str) -> Result<()> {
    let mut again = open(path)?;
    if identity(input)? != identity(&again)? || transfer(&mut again, len, std::io::sink())? != hash
    {
        return Err(CHANGED);
    }
    check_neighbors(path)?;
    check_neighbors(&fs::canonicalize(path).map_err(|_| CHANGED)?)?;
    Ok(())
}

fn publish(
    path: &Path,
    input: &mut File,
    len: u64,
    expected: Option<&str>,
    target: Option<&Path>,
) -> Result<String> {
    let mut staged = target
        .map(|dest| NamedTempFile::new_in(dest.parent().ok_or(FAILED)?).map_err(|_| FAILED))
        .transpose()?;
    let hash = if let Some(temp) = &mut staged {
        let hash = transfer(input, len, temp.as_file_mut())?;
        temp.as_file().sync_all().map_err(|_| FAILED)?;
        if transfer(temp.as_file_mut(), len, std::io::sink()).map_err(|_| FAILED)? != hash {
            return Err(FAILED);
        }
        hash
    } else {
        expected.ok_or(CHANGED)?.to_owned()
    };
    if expected.is_some_and(|digest| digest != hash) {
        return Err(CHANGED);
    }
    unchanged(path, input, len, &hash)?;
    if let (Some(staged), Some(dest)) = (staged, target) {
        if destination(dest)? != dest || staged.reopen().is_err() {
            return Err(FAILED);
        }
        staged.persist_noclobber(dest).map_err(|_| FAILED)?;
    }
    Ok(hash)
}

impl Library {
    /// No native library or model is initialized. Only a confirmed backup
    /// creates a file, and the return value never contains paths or row data.
    pub fn inspect_legacy_database(
        input: &Path,
        backup: Option<&Path>,
        confirm: bool,
    ) -> Result<Value> {
        if backup.is_some() != confirm {
            return Err("原样备份必须同时提供 --backup 新文件和 --confirm。");
        }
        let path = locate(input)?;
        let mut file = open(&path)?;
        let len = file.metadata().map_err(|_| CHANGED)?.len();
        let mut state = header(&mut file, len)?;
        let mut counts = None;
        let mut digest = None;
        if matches!(state, State::Checked) {
            let mut bytes = vec![0; len as usize];
            file.rewind()
                .and_then(|()| file.read_exact(&mut bytes))
                .map_err(|_| CHANGED)?;
            digest = Some(sha256(&bytes));
            match schema::inspect(&bytes) {
                Ok(Some(summary)) => counts = Some(summary),
                Ok(None) => state = State::Other,
                Err(_) => state = State::Damaged,
            }
        }
        let checked = matches!(state, State::Checked);
        let target = if matches!(state, State::Other) {
            None
        } else {
            backup.map(destination).transpose()?
        };
        if target.is_some() || digest.is_some() {
            digest = Some(publish(
                &path,
                &mut file,
                len,
                digest.as_deref(),
                target.as_deref(),
            )?);
        }
        let (inspection, message) = state.outcome();
        let users_table_present = counts.as_ref().map(|tables| tables.get("users").is_some());
        let message = if users_table_present == Some(false) {
            "旧库的四张表结构和 SQLite 完整性检查通过。未发现 users 表，无法判断它是否曾经存在。"
        } else {
            message
        };
        let action = match (target.is_some(), checked) {
            (false, _) => "none",
            (true, true) => "verified_copy",
            (true, false) => "raw_unverified",
        };
        Ok(json!({
            "status": if checked || target.is_some() { "ok" } else { "error" },
            "inspection": inspection, "message": message, "bytes": len, "sha256": digest,
            "checked": checked, "counts": counts, "users_table_present": users_table_present,
            "backup": action, "imported": false,
        }))
    }
}
