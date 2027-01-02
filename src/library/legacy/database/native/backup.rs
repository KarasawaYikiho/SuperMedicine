//! Offline backups contain only the two sanitized database images. The
//! manifest binds their exact output bytes. There is no common identity in
//! pre-existing source files, and a checksum is not a signature.
mod image;
mod output;
mod restore;
#[cfg(test)]
mod tests;

use super::super::{identity, open, transfer};
use super::{Checked, LIBRARY, Library, RESEARCH, Store, absolute, inspect, source, unchanged};
use crate::checksum::sha256;
use output::{Directory, Output};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::Path,
};

type Result<T> = std::result::Result<T, &'static str>;
const MANIFEST: &str = "manifest.json";
const PATH: &str = "请选择本机普通目录，源和目标须分开，目标目录不能已存在。";
const SOURCE: &str =
    "请先关闭应用并执行 diagnose data。两个数据库均须通过检查，每个文件不超过 256 MiB。";
const CHANGE: &str = "读取期间数据库、目录或旁路文件发生变化，请关闭应用后重试。";
const FAILED: &str = "写入或复核失败。请检查目录权限、可用空间及文件系统是否支持目录独占改名。";
const INVALID: &str = "备份文件、数据结构或校验清单不匹配，请核对完整备份。";
const PRIVATE: &str = "无法确认备份中的本机授权和模型密钥均已移除，已停止操作。";
const CLEANUP: &str = "操作未能完成核验，目标或暂存目录中可能有无法安全清理的文件，请核对后处理。";
const DIGEST: &str = "请使用创建备份时保存的 64 位十六进制清单 SHA-256，核对来源后再试。";

#[derive(Serialize)]
struct Entry {
    file: &'static str,
    application: &'static str,
    schema_version: u32,
    bytes: u64,
    sha256: String,
}

impl Entry {
    fn new(store: &'static Store, bytes: u64, digest: String) -> Self {
        Self {
            file: store.file,
            application: std::str::from_utf8(&store.application).expect("fixed ASCII ID"),
            schema_version: store.version,
            bytes,
            sha256: digest,
        }
    }
}

#[derive(Serialize)]
struct Manifest<'a> {
    format: &'static str,
    version: u32,
    contents: &'static str,
    permissions: &'static str,
    credentials: &'static str,
    library: &'a Entry,
    research: &'a Entry,
    pair_sha256: String,
}

fn manifest(library: &Entry, research: &Entry) -> Result<Vec<u8>> {
    let pair =
        serde_json::to_vec(&("supermedicine-native-v1", library, research)).map_err(|_| FAILED)?;
    let receipt = Manifest {
        format: "supermedicine-native-backup",
        version: 1,
        contents: "native_databases_only",
        permissions: "sandbox_no_grants_or_tickets",
        credentials: "omitted_reentry_required",
        library,
        research,
        pair_sha256: sha256(&pair),
    };
    serde_json::to_vec_pretty(&receipt).map_err(|_| FAILED)
}

fn result(action: &str, manifest: &[u8]) -> Value {
    json!({"status":"ok","action":action,"manifest_sha256":sha256(manifest),
        "scope":"native_databases_only","workspace_scope":"all",
        "credentials":"omitted","permission_mode":"sandbox",
        "message":"已核验两库和清单。外部文件未复制，原有密钥需重新输入。请对照原设备核对数据来源和记录数量。"})
}

// Pin both files before streaming either. The double hash and stamp checks
// detect replacements or writes on platforms without mandatory sharing.
struct Pin {
    file: File,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    change: (i64, i64),
}

impl Pin {
    fn new(path: &Path) -> Result<Self> {
        let file = open(path).map_err(|_| SOURCE)?;
        let meta = file.metadata().map_err(|_| SOURCE)?;
        #[cfg(unix)]
        let change = {
            use std::os::unix::fs::MetadataExt;
            (meta.ctime(), meta.ctime_nsec())
        };
        Ok(Self {
            file,
            modified: meta.modified().map_err(|_| SOURCE)?,
            #[cfg(unix)]
            change,
        })
    }
    fn check(&self, path: &Path, data: &Checked) -> Result<()> {
        let meta = self.file.metadata().map_err(|_| CHANGE)?;
        if identity(&self.file).map_err(|_| CHANGE)? != identity(&data.file).map_err(|_| CHANGE)?
            || meta.len() != data.len
            || meta.modified().ok() != Some(self.modified)
        {
            return Err(CHANGE);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (meta.ctime(), meta.ctime_nsec()) != self.change {
                return Err(CHANGE);
            }
        }
        unchanged(path, &self.file, data.len, &data.digest).map_err(|_| CHANGE)
    }
}

struct Pair {
    root: Directory,
    pins: [Pin; 2],
    stores: [Checked; 2],
}

const STORES: [&Store; 2] = [&LIBRARY, &RESEARCH];

impl Pair {
    fn read(root: Directory) -> Result<Self> {
        let a = Pin::new(&root.path.join(LIBRARY.file))?;
        let b = Pin::new(&root.path.join(RESEARCH.file))?;
        let one = inspect(&root.path, &LIBRARY).map_err(|_| SOURCE)?;
        let two = inspect(&root.path, &RESEARCH).map_err(|_| SOURCE)?;
        let pair = Self {
            root,
            pins: [a, b],
            stores: [one, two],
        };
        pair.check()?;
        Ok(pair)
    }

    fn check(&self) -> Result<()> {
        self.root.check()?;
        for (i, store) in STORES.iter().enumerate() {
            self.pins[i].check(&self.root.path.join(store.file), &self.stores[i])?;
        }
        self.root.check()
    }
}

fn inventory(root: &Path) -> Result<()> {
    contents(root, true)
}

fn contents(root: &Path, backup: bool) -> Result<()> {
    let mut names = fs::read_dir(root)
        .map_err(|_| INVALID)?
        .take(4)
        .map(|item| item.map(|e| e.file_name()).map_err(|_| INVALID))
        .collect::<Result<Vec<_>>>()?;
    names.sort();
    let expected: &[&str] = if backup {
        &[LIBRARY.file, MANIFEST, RESEARCH.file]
    } else {
        &[LIBRARY.file, RESEARCH.file]
    };
    if names.as_slice() != expected {
        return Err(INVALID);
    }
    Ok(())
}

// Retain the manifest and both verified source files through the final
// source check. Never reopen unpinned paths to obtain the restore bytes.
struct Verified {
    pair: Pair,
    receipt: File,
    hash: String,
    bytes: Vec<u8>,
}

impl Verified {
    fn read(root: &Path, expected: Option<&str>) -> Result<Self> {
        let root = Directory::open(root)?;
        inventory(&root.path)?;
        let path = root.path.join(MANIFEST);
        let mut receipt = source::checked_file(&path).map_err(|_| INVALID)?;
        let len = receipt.metadata().map_err(|_| INVALID)?.len();
        if !(1..=4096).contains(&len) {
            return Err(INVALID);
        }
        let mut bytes = Vec::with_capacity(len as usize);
        let hash = transfer(&mut receipt, len, &mut bytes).map_err(|_| INVALID)?;
        if expected.is_some_and(|digest| !digest.eq_ignore_ascii_case(&hash)) {
            return Err(DIGEST);
        }
        let mut pair = Pair::read(root).map_err(|_| INVALID)?;
        let a = image::validate(&LIBRARY, &mut pair.stores[0])?;
        let b = image::validate(&RESEARCH, &mut pair.stores[1])?;
        // Compare a canonical reconstruction. Never treat manifest strings as
        // paths, SQL or trusted metadata. Unknown and duplicate fields fail too.
        if bytes != manifest(&a, &b)? {
            return Err(INVALID);
        }
        let verified = Self {
            pair,
            receipt,
            hash,
            bytes,
        };
        verified.check()?;
        Ok(verified)
    }

    fn check(&self) -> Result<()> {
        self.pair.check()?;
        let root = &self.pair.root;
        unchanged(
            &root.path.join(MANIFEST),
            &self.receipt,
            self.bytes.len() as u64,
            &self.hash,
        )
        .map_err(|_| INVALID)?;
        inventory(&root.path)?;
        root.check()
    }
}

impl Library {
    pub fn backup_native_data(root: &Path, target: &Path, confirm: bool) -> Result<Value> {
        if !confirm {
            return Err("创建离线备份需要 --confirm。");
        }
        let root = Directory::open(root)?;
        if source::exists(&root.path.join(MANIFEST)).map_err(|_| PATH)? {
            return Err("请直接校验已有备份，备份来源须为原生数据目录。");
        }
        let mut pair = Pair::read(root)?;
        let mut out = Output::create(&pair.root, target)?;
        let attempt = (|| {
            let a = image::export(&LIBRARY, &mut pair.stores[0], &mut out)?;
            let b = image::export(&RESEARCH, &mut pair.stores[1], &mut out)?;
            pair.check()?;
            let receipt = manifest(&a, &b)?;
            out.write(MANIFEST, &receipt)?;
            if Verified::read(&out.root.path, None)?.bytes != receipt {
                return Err(FAILED);
            }
            Ok(result("backup_created", &receipt))
        })();
        let value = match attempt {
            Ok(value) => value,
            Err(error) => return Err(out.fail(error)),
        };
        out.publish(true, || pair.check())?;
        Ok(value)
    }

    pub fn verify_native_backup(
        root: &Path,
        expected_manifest_sha256: Option<&str>,
    ) -> Result<Value> {
        Ok(result(
            "backup_verified",
            &Verified::read(root, expected_manifest_sha256)?.bytes,
        ))
    }
}
