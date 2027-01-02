//! Local Web credentials. Keep only the digest after loading the token file.
use crate::app::{Error, Result};
use axum::http::{HeaderMap, header::AUTHORIZATION};
use constant_time_eq::constant_time_eq_32;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::Read,
    path::Path,
};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

#[path = "../../shared/access_token.rs"]
mod syntax;
#[cfg(test)]
use syntax::MIN_TOKEN;
use syntax::{MAX_TOKEN, valid};
const MAX_FILE: u64 = MAX_TOKEN as u64 + 2;
const INVALID: Error = Error::Invalid("请提供本机单行访问令牌文件，使用 32 至 512 个有效字符。");

#[derive(Clone)]
pub(super) struct AccessToken([u8; 32]);

impl AccessToken {
    pub(super) fn load(path: &Path) -> Result<Self> {
        let (file, len) = open_local(path, MAX_FILE).ok_or(INVALID)?;
        let mut data = Zeroizing::new(Vec::with_capacity(len as usize + 1));
        file.take(len + 1)
            .read_to_end(&mut data)
            .map_err(|_| INVALID)?;
        if data.len() as u64 != len {
            return Err(INVALID);
        }
        let token = data
            .strip_suffix(b"\r\n")
            .or_else(|| data.strip_suffix(b"\n"))
            .unwrap_or(&data);
        if !valid(token) {
            return Err(INVALID);
        }
        Ok(Self(Sha256::digest(token).into()))
    }

    pub(super) fn accepts(&self, headers: &HeaderMap) -> bool {
        let mut values = headers.get_all(AUTHORIZATION).iter();
        let (Some(value), None) = (values.next(), values.next()) else {
            return false;
        };
        let Some((scheme, token)) = value.to_str().ok().and_then(|v| v.split_once(' ')) else {
            return false;
        };
        scheme.eq_ignore_ascii_case("Bearer")
            && valid(token.as_bytes())
            && constant_time_eq_32(&self.0, &Sha256::digest(token.as_bytes()).into())
    }
}

fn linked(meta: &Metadata) -> bool {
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
fn local_spelling(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    // Reject UNC, device paths and mixed separator variants before any I/O.
    let bytes = path.as_os_str().as_encoded_bytes();
    if bytes
        .get(..2)
        .is_some_and(|pair| pair.iter().all(|b| matches!(b, b'/' | b'\\')))
    {
        return false;
    }
    path.components().all(|part| match part {
        Component::Prefix(p) => matches!(p.kind(), Prefix::Disk(_)) && path.is_absolute(),
        Component::Normal(name) => !name.as_encoded_bytes().contains(&b':'),
        _ => true,
    })
}

fn directory(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(target_os = "macos")]
    if linked(&meta) && matches!(path.to_str(), Some("/tmp" | "/var" | "/etc")) {
        // macOS exposes these root-owned aliases to /private by default.
        let expected = Path::new("/private").join(path.file_name().unwrap());
        return path.canonicalize().is_ok_and(|p| p == expected);
    }
    meta.is_dir() && !linked(&meta)
}

/// Shared by token and TLS loading. Visit ancestors from the root down, so a
/// directory link cannot redirect a later check. Return the checked handle.
pub(super) fn open_local(path: &Path, max: u64) -> Option<(File, u64)> {
    #[cfg(windows)]
    if !local_spelling(path) {
        return None;
    }
    let absolute = std::path::absolute(path).ok()?;
    #[cfg(windows)]
    if !local_spelling(&absolute) {
        return None;
    }
    let parents = absolute.parent()?.ancestors().collect::<Vec<_>>();
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        // A mapped drive can resolve to a UNC root despite its drive letter.
        let root = parents.last()?.canonicalize().ok()?;
        if !matches!(root.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return None;
        }
    }
    if !parents.into_iter().rev().all(directory) {
        return None;
    }
    let before = fs::symlink_metadata(&absolute).ok()?;
    if !before.is_file() || linked(&before) || !(1..=max).contains(&before.len()) {
        return None;
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT and FILE_SHARE_READ.
        options.custom_flags(0x0020_0000).share_mode(1);
    }
    let file = options.open(absolute).ok()?;
    let actual = file.metadata().ok()?;
    if !actual.is_file() || linked(&actual) || actual.len() != before.len() {
        return None;
    }
    #[cfg(windows)]
    if winapi_util::file::information(&file)
        .ok()?
        .number_of_links()
        != 1
    {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if actual.nlink() != 1 || (actual.dev(), actual.ino()) != (before.dev(), before.ino()) {
            return None;
        }
    }
    Some((file, actual.len()))
}
