//! Only open ordinary files below validated directories. Do not canonicalize
//! before checking ancestors: that would silently follow a link in the backup.
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
};

use super::super::{LibraryError::InvalidLegacy, Result, storage};

pub(super) fn absolute(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(InvalidLegacy);
    }
    #[cfg(windows)]
    for part in path.components() {
        use std::path::Prefix;
        match part {
            Component::Prefix(p)
                if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
                    || !path.is_absolute() =>
            {
                return Err(InvalidLegacy);
            }
            Component::Normal(name) if name.to_string_lossy().contains(':') => {
                return Err(InvalidLegacy);
            }
            _ => {}
        }
    }
    std::path::absolute(path).map_err(|_| InvalidLegacy)
}

/// Check components from the root downward, never skipping a reparse point.
/// Missing optional branches are distinct from access errors or broken links.
pub(super) fn directory(path: &Path) -> Result<bool> {
    let mut part = PathBuf::new();
    for component in path.components() {
        part.push(component.as_os_str());
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        if !exists(&part)? {
            return Ok(false);
        }
        storage::directory(&part).map_err(|_| InvalidLegacy)?;
    }
    Ok(true)
}

pub(super) fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(InvalidLegacy),
    }
}

pub(super) fn checked_file(path: &Path) -> Result<File> {
    if !directory(path.parent().ok_or(InvalidLegacy)?)? {
        return Err(InvalidLegacy);
    }
    let before = fs::symlink_metadata(path).map_err(|_| InvalidLegacy)?;
    if !before.is_file() {
        return Err(InvalidLegacy);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        if before.file_attributes() & 0x400 != 0 {
            return Err(InvalidLegacy);
        }
        // FILE_FLAG_OPEN_REPARSE_POINT and FILE_SHARE_READ.
        options.custom_flags(0x0020_0000).share_mode(1);
    }
    let file = options.open(path).map_err(|_| InvalidLegacy)?;
    let actual = file.metadata().map_err(|_| InvalidLegacy)?;
    if !actual.is_file() {
        return Err(InvalidLegacy);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if actual.file_attributes() & 0x400 != 0
            || winapi_util::file::information(&file)
                .map_err(|_| InvalidLegacy)?
                .number_of_links()
                != 1
        {
            return Err(InvalidLegacy);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if actual.nlink() != 1 || (actual.dev(), actual.ino()) != (before.dev(), before.ino()) {
            return Err(InvalidLegacy);
        }
    }
    Ok(file)
}

pub(super) fn read(path: &Path, max: usize) -> Result<Vec<u8>> {
    let bytes = read_allow_empty(path, max)?;
    if bytes.is_empty() {
        return Err(InvalidLegacy);
    }
    Ok(bytes)
}

pub(super) fn read_allow_empty(path: &Path, max: usize) -> Result<Vec<u8>> {
    let file = checked_file(path)?;
    let len = file.metadata().map_err(|_| InvalidLegacy)?.len();
    if len > max as u64 {
        return Err(InvalidLegacy);
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| InvalidLegacy)?;
    if bytes.len() as u64 != len {
        return Err(InvalidLegacy);
    }
    Ok(bytes)
}
