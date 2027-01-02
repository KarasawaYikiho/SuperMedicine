//! Unix only. Hold directory descriptors through the final open. Never follow
//! a path component, block on a FIFO, or replace the user's existing key.
use super::{E, Result, Store, Zeroizing, random_key};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat, fstat, open, openat, stat, statat};
use rustix::process::geteuid;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Component, Path};

fn same_file(left: &Stat, right: &Stat) -> bool {
    left.st_dev == right.st_dev && left.st_ino == right.st_ino
}

fn private_file(meta: &Stat) -> bool {
    let mode = Mode::from_raw_mode(meta.st_mode);
    FileType::from_raw_mode(meta.st_mode) == FileType::RegularFile
        && meta.st_uid == geteuid().as_raw()
        && meta.st_nlink == 1
        && (mode == Mode::RUSR || mode == (Mode::RUSR | Mode::WUSR))
}

fn parent<'a>(root: &Path, path: &'a Path) -> Result<(OwnedFd, &'a OsStr)> {
    let raw = path.as_os_str().as_encoded_bytes();
    if !path.is_absolute() || path.starts_with(root) || raw.ends_with(b"/") || raw.ends_with(b"/.")
    {
        return Err(E::KeyFile);
    }
    let mut parts = path.components();
    let Some(Component::Normal(leaf)) = parts.next_back() else {
        return Err(E::KeyFile);
    };
    let data = stat(root).map_err(|_| E::KeyFile)?;
    let flags =
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let mut directory = open("/", flags, Mode::empty()).map_err(|_| E::KeyFile)?;
    for component in parts {
        match component {
            Component::RootDir => (),
            Component::Normal(name) => {
                directory =
                    openat(&directory, name, flags, Mode::empty()).map_err(|_| E::KeyFile)?;
            }
            _ => return Err(E::KeyFile),
        }
        // Also catch aliases on case-insensitive filesystems and bind mounts.
        if same_file(&fstat(&directory).map_err(|_| E::KeyFile)?, &data) {
            return Err(E::KeyFile);
        }
    }
    Ok((directory, leaf))
}

fn check_open_file(directory: &OwnedFd, leaf: &OsStr, file: &File) -> Result<()> {
    let actual = fstat(file).map_err(|_| E::KeyFile)?;
    let named = statat(directory, leaf, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| E::KeyFile)?;
    if actual.st_size != 32
        || named.st_size != 32
        || !private_file(&actual)
        || !private_file(&named)
        || !same_file(&actual, &named)
    {
        return Err(E::KeyFile);
    }
    Ok(())
}

pub(super) fn load(root: &Path, path: &Path) -> Result<Store> {
    let (directory, leaf) = parent(root, path)?;
    let before = statat(&directory, leaf, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| E::KeyFile)?;
    if !private_file(&before) || before.st_size != 32 {
        return Err(E::KeyFile);
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let mut file =
        File::from(openat(&directory, leaf, flags, Mode::empty()).map_err(|_| E::KeyFile)?);
    let actual = fstat(&file).map_err(|_| E::KeyFile)?;
    if !same_file(&before, &actual) || !private_file(&actual) || actual.st_size != 32 {
        return Err(E::KeyFile);
    }
    let mut key = Zeroizing::new([0; 32]);
    file.read_exact(&mut key[..]).map_err(|_| E::KeyFile)?;
    if file.read(&mut [0]).map_err(|_| E::KeyFile)? != 0 {
        return Err(E::KeyFile);
    }
    check_open_file(&directory, leaf, &file)?;
    Store::file(&key)
}

pub(in crate::research) fn create(root: &Path, path: &Path) -> Result<()> {
    let (directory, leaf) = parent(root, path)?;
    let key = random_key()?;
    let flags = OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::CREATE | OFlags::EXCL;
    let fd = openat(&directory, leaf, flags, Mode::RUSR | Mode::WUSR).map_err(|_| E::KeyFile)?;
    let mut file = File::from(fd);
    if !private_file(&fstat(&file).map_err(|_| E::KeyFile)?) {
        return Err(E::KeyFile);
    }
    file.write_all(&key[..])
        .and_then(|()| file.sync_all())
        .map_err(|_| E::KeyFile)?;
    check_open_file(&directory, leaf, &file)
}

#[cfg(test)]
mod tests;
