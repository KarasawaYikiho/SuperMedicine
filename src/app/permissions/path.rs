//! Parse without consulting the host. Only the local CLI calls inspect().
use super::{Error, Result};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

pub(super) const BAD: Error =
    Error::Invalid("请使用本机普通路径，不含上级跳转、设备名、网络地址或链接。");
const UNAVAILABLE: Error = Error::Invalid("无法核对本机文件或目录。请检查路径、授权和链接。");

pub(in crate::app) fn data_root(path: &Path) -> Result<PathBuf> {
    let base = path.canonicalize().map_err(|_| Error::Internal)?;
    #[cfg(windows)]
    if let Some(local) = base.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && matches!(Path::new(local).components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
    {
        return Ok(PathBuf::from(local));
    }
    Ok(base)
}

fn reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            n.chars().count() == 1
                && n.starts_with([
                    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
                ])
        })
    })
}

/// Relative checks always mean paths beneath the native data directory. External
/// grants must be absolute so the CLI and browser can agree on their meaning.
pub(super) fn parse(input: &str, base: Option<&Path>) -> Result<PathBuf> {
    let raw = input
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(input);
    if raw.is_empty()
        || raw.len() > 4096
        || raw.trim() != raw
        || raw.chars().any(char::is_control)
        || raw.contains(['?', '*', '"', '<', '>', '|'])
        || raw.starts_with("//")
        || raw.starts_with(r"\\")
        || (!cfg!(windows) && raw.contains('\\'))
    {
        return Err(BAD);
    }
    let path = Path::new(raw);
    let mut local = if path.is_absolute() {
        PathBuf::new()
    } else {
        base.ok_or(BAD)?.to_owned()
    };
    for part in path.components() {
        match part {
            Component::Prefix(p) => {
                if !path.is_absolute() || !matches!(p.kind(), std::path::Prefix::Disk(_)) {
                    return Err(BAD);
                }
                local.push(p.as_os_str());
            }
            Component::RootDir if path.is_absolute() => local.push(part.as_os_str()),
            Component::Normal(n) => {
                let name = n.to_str().ok_or(BAD)?;
                if name.contains(':') || name.ends_with([' ', '.']) || reserved(name) {
                    return Err(BAD);
                }
                local.push(n);
            }
            Component::CurDir => {}
            _ => return Err(BAD),
        }
    }
    if !local.is_absolute() || local.to_str().is_none_or(|s| s.len() > 4096) {
        return Err(BAD);
    }
    Ok(local)
}

pub(super) struct Entry {
    pub(super) identity: String,
    pub(super) size: u64,
    pub(super) file: bool,
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

#[cfg(windows)]
fn entry(path: &Path, prior: &fs::Metadata) -> Result<Entry> {
    use std::os::windows::fs::OpenOptionsExt;
    // Metadata-only access. Never open the target of a reparse point.
    let handle = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(0x0200_0000 | 0x0020_0000)
        .open(path)
        .map_err(|_| UNAVAILABLE)?;
    let meta = handle.metadata().map_err(|_| UNAVAILABLE)?;
    let info = winapi_util::file::information(&handle).map_err(|_| UNAVAILABLE)?;
    if linked(&meta)
        || meta.is_file() != prior.is_file()
        || meta.is_dir() != prior.is_dir()
        || (meta.is_file() && info.number_of_links() != 1)
    {
        return Err(UNAVAILABLE);
    }
    Ok(Entry {
        identity: format!("{}:{}", info.volume_serial_number(), info.file_index()),
        size: meta.len(),
        file: meta.is_file(),
    })
}

#[cfg(unix)]
fn entry(_path: &Path, meta: &fs::Metadata) -> Result<Entry> {
    use std::os::unix::fs::MetadataExt;
    if meta.is_file() && meta.nlink() != 1 {
        return Err(UNAVAILABLE);
    }
    Ok(Entry {
        identity: format!("{}:{}", meta.dev(), meta.ino()),
        size: meta.len(),
        file: meta.is_file(),
    })
}

/// Walk in order so a static link or junction cannot redirect even a probe.
/// The result cannot be used as a capability for a later open or execution.
pub(super) fn inspect(path: &Path) -> Result<Option<Entry>> {
    let mut part = PathBuf::new();
    for component in path.components() {
        part.push(component.as_os_str());
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        let meta = match fs::symlink_metadata(&part) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(UNAVAILABLE),
        };
        if linked(&meta) || !(meta.is_dir() || (part == path && meta.is_file())) {
            return Err(UNAVAILABLE);
        }
        if part == path {
            return entry(path, &meta).map(Some);
        }
    }
    Err(UNAVAILABLE)
}

pub(super) fn directory(path: &Path) -> Result<String> {
    Ok(inspect(path)?
        .filter(|e| !e.file)
        .ok_or(UNAVAILABLE)?
        .identity)
}
