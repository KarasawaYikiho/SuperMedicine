//! Only this invocation's new directory may be restricted or cleaned up.
//! Pin each ancestor on Windows, including while icacls operates by name.
use super::{
    CHANGE, CLEANUP, FAILED, LIBRARY, MANIFEST, PATH, RESEARCH, Result, absolute, identity, sha256,
    source, transfer,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempPath};

type Id = (u64, u64);

pub(super) struct Directory {
    pub(super) path: PathBuf,
    handle: File,
    #[cfg(windows)]
    _parents: Vec<File>,
}

fn directory_handle(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // BACKUP_SEMANTICS | OPEN_REPARSE_POINT, no FILE_SHARE_DELETE.
        options
            .access_mode(0)
            .custom_flags(0x0220_0000)
            .share_mode(3);
    }
    let file = options.open(path).map_err(|_| PATH)?;
    let metadata = file.metadata().map_err(|_| PATH)?;
    if !metadata.is_dir() {
        return Err(PATH);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(PATH);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let before = fs::symlink_metadata(path).map_err(|_| PATH)?;
        if !before.is_dir() || (metadata.dev(), metadata.ino()) != (before.dev(), before.ino()) {
            return Err(PATH);
        }
    }
    Ok(file)
}

impl Directory {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let path = absolute(path).map_err(|_| PATH)?;
        if !source::directory(&path).map_err(|_| PATH)? {
            return Err(PATH);
        }
        #[cfg(windows)]
        let parents = path
            .ancestors()
            .skip(1)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(directory_handle)
            .collect::<Result<Vec<_>>>()?;
        let handle = directory_handle(&path)?;
        Ok(Self {
            path,
            handle,
            #[cfg(windows)]
            _parents: parents,
        })
    }
    fn id(&self) -> Result<Id> {
        identity(&self.handle).map_err(|_| CHANGE)
    }
    pub(super) fn check(&self) -> Result<()> {
        let other = Self::open(&self.path)?;
        if other.id()? != self.id()? {
            return Err(CHANGE);
        }
        Ok(())
    }
    fn empty(&self) -> bool {
        self.check().is_ok() && fs::read_dir(&self.path).is_ok_and(|mut d| d.next().is_none())
    }
    #[cfg(windows)]
    fn restrict(&self) -> Result<()> {
        use std::{
            os::windows::fs::MetadataExt,
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        // No PATH lookup, shell, traversal, inherited grants or localized account names.
        // Nonstandard Windows installations fail closed.
        const TOOL: &str = r"C:\Windows\System32\icacls.exe";
        let tool = Path::new(TOOL);
        let system = Self::open(tool.parent().ok_or(FAILED)?)?;
        let metadata = fs::symlink_metadata(tool).map_err(|_| FAILED)?;
        if !std::env::var("SystemRoot").is_ok_and(|s| s.eq_ignore_ascii_case(r"C:\Windows"))
            || !metadata.is_file()
            || metadata.file_attributes() & 0x400 != 0
            || !self.empty()
        {
            return Err(FAILED);
        }
        let status = Command::new(tool)
            .current_dir(&system.path)
            .env_clear()
            .env("SystemRoot", r"C:\Windows")
            .env("WINDIR", r"C:\Windows")
            .arg(&self.path)
            .args([
                "/inheritance:r",
                "/grant:r",
                "*S-1-3-4:(OI)(CI)F",
                "/L",
                "/Q",
            ])
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|_| FAILED)?;
        if !status.success() || !self.empty() {
            return Err(FAILED);
        }
        Ok(())
    }
    #[cfg(unix)]
    fn restrict(&self) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        if !self.empty()
            || self
                .handle
                .metadata()
                .map_err(|_| FAILED)?
                .permissions()
                .mode()
                & 0o077
                != 0
        {
            return Err(FAILED);
        }
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    fn restrict(&self) -> Result<()> {
        Err(FAILED)
    }
}

struct Published {
    name: &'static str,
    id: Id,
    len: u64,
    hash: String,
}

impl Published {
    fn check(&self, root: &Directory) -> Result<()> {
        root.check()?;
        let mut file = source::checked_file(&root.path.join(self.name)).map_err(|_| FAILED)?;
        if identity(&file).map_err(|_| FAILED)? != self.id
            || transfer(&mut file, self.len, io::sink()).map_err(|_| FAILED)? != self.hash
        {
            return Err(FAILED);
        }
        Ok(())
    }
}

pub(super) struct Output {
    pub(super) root: Directory,
    parent: Directory,
    target: PathBuf,
    files: Vec<Published>,
}

impl Output {
    pub(super) fn create(source: &Directory, target: &Path) -> Result<Self> {
        let path = absolute(target).map_err(|_| PATH)?;
        #[cfg(windows)]
        if path.components().any(|part| {
            matches!(part,std::path::Component::Normal(n)
                if n.to_string_lossy().contains(['*','?','"','<','>','|']))
        }) {
            return Err(PATH);
        }
        let parent = Directory::open(path.parent().ok_or(PATH)?)?;
        let src = source.id()?;
        for ancestor in parent.path.ancestors() {
            if identity(&directory_handle(ancestor)?).map_err(|_| PATH)? == src {
                return Err(PATH);
            }
        }
        if source::exists(&path).map_err(|_| PATH)? {
            return Err(PATH);
        }
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        parent.check()?;
        // Reserve an unpredictable sibling. No incomplete data directory
        // is ever installed at the requested name.
        let target = path;
        let path = parent.path.join(format!(
            ".supermedicine-{}.partial",
            uuid::Uuid::new_v4().simple()
        ));
        builder.create(&path).map_err(|_| PATH)?;
        // If ownership cannot be established, leave the path untouched.
        let root = Directory::open(&path).map_err(|_| CLEANUP)?;
        let out = Self {
            root,
            parent,
            target,
            files: Vec::new(),
        };
        if out
            .parent
            .check()
            .and_then(|()| out.root.restrict())
            .is_err()
        {
            return Err(if out.cleanup() { FAILED } else { CLEANUP });
        }
        Ok(out)
    }
    pub(super) fn write(&mut self, name: &'static str, bytes: &[u8]) -> Result<()> {
        if ![LIBRARY.file, RESEARCH.file, MANIFEST].contains(&name) {
            return Err(PATH);
        }
        self.root.check()?;
        let path = self.root.path.join(name);
        let mut file = NamedTempFile::new_in(&self.root.path).map_err(|_| FAILED)?;
        let entry = Published {
            name,
            id: identity(file.as_file()).map_err(|_| FAILED)?,
            len: bytes.len() as u64,
            hash: sha256(bytes),
        };
        file.write_all(bytes)
            .and_then(|()| file.as_file().sync_all())
            .map_err(|_| FAILED)?;
        if transfer(file.as_file_mut(), entry.len, io::sink()).map_err(|_| FAILED)? != entry.hash
            || file.reopen().is_err()
        {
            return Err(FAILED);
        }
        self.root.check()?;
        drop(file.persist_noclobber(path).map_err(|_| FAILED)?);
        self.files.push(entry);
        self.files.last().ok_or(FAILED)?.check(&self.root)
    }
    pub(super) fn check(&self) -> Result<()> {
        self.parent.check()?;
        for file in &self.files {
            file.check(&self.root)?;
        }
        #[cfg(unix)]
        self.root
            .handle
            .sync_all()
            .and_then(|()| self.parent.handle.sync_all())
            .map_err(|_| FAILED)?;
        self.root.check()
    }
    pub(super) fn fail(self, error: &'static str) -> &'static str {
        if self.cleanup() { error } else { CLEANUP }
    }

    // Publish a complete sibling in one no-replace move. TempPath only
    // performs the move: it must never unlink a path on our behalf. On
    // systems without a no-replace directory rename, fail closed.
    pub(super) fn publish(
        self,
        backup: bool,
        check_source: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let prepare = (|| {
            self.check()?;
            super::contents(&self.root.path, backup)?;
            check_source()?;
            self.parent.check()?;
            self.root.check()?;
            if source::exists(&self.target).map_err(|_| PATH)? {
                return Err(PATH);
            }
            let mut temp = TempPath::try_from_path(self.root.path.clone()).map_err(|_| FAILED)?;
            temp.disable_cleanup(true);
            Ok((self.root.id()?, temp))
        })();
        let (id, temp) = match prepare {
            Ok(ready) => ready,
            Err(error) => return Err(self.fail(error)),
        };
        let Self {
            root,
            parent,
            target,
            files,
        } = self;
        let old = root.path.clone();
        // The leaf's handle denies DELETE sharing. Keep the parent and all
        // its ancestors pinned through the move and the identity check.
        drop(root);
        let moved = temp.persist_noclobber(&target).is_ok();
        let root = Directory::open(if moved { &target } else { &old }).map_err(|_| CLEANUP)?;
        if root.id().ok() != Some(id) {
            return Err(CLEANUP);
        }
        let out = Self {
            root,
            parent,
            target,
            files,
        };
        if !moved {
            return Err(out.fail(FAILED));
        }
        // Once published another process might use the complete directory.
        // A failed postcondition must not remove an active database.
        out.check()
            .and_then(|()| super::contents(&out.root.path, backup))
            .map_err(|_| CLEANUP)
    }

    pub(super) fn cleanup(self) -> bool {
        if self.parent.check().is_err() {
            return false;
        }
        for file in self.files.iter().rev() {
            if file.check(&self.root).is_ok() {
                let _ = fs::remove_file(self.root.path.join(file.name));
            }
        }
        if !self.root.empty() {
            return false;
        }
        let path = self.root.path.clone();
        drop(self.root);
        fs::remove_dir(path).is_ok()
    }
}
