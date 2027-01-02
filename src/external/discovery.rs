//! Explicit local discovery. Stop at a manifest, including an invalid one.
//! A manifest in an untrusted tree cannot choose which adjacent file to read.
use super::{BAD, Error, Result, Snapshot, Value, json, manifest};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const DEPTH: usize = 4;
const ENTRIES: usize = 2048;
const DIRS: usize = 256;
const CANDIDATES: usize = 64;
const BYTES: usize = 16 * 1024 * 1024;
const LIMIT: Error = Error::Invalid(
    "扫描范围过大，请选择较小的工具目录。最多检查 256 个目录、2048 个条目、64 份清单和 16 MiB 内容。",
);

struct Search<'a> {
    language: Option<&'a str>,
    root: &'a Path,
    groups: Value,
    dirs: usize,
    entries: usize,
    manifests: usize,
    rejected: usize,
    skipped: usize,
    remaining: usize,
}

impl Search<'_> {
    fn candidate(&mut self, folder: &Path) -> Result<()> {
        let yaml = manifest::read_bounded(
            &folder.join("tool.yaml"),
            manifest::MANIFEST_BYTES,
            &mut self.remaining,
        )?;
        let declared = manifest::Manifest::parse(&yaml)?;
        if self.language.is_some_and(|s| s != declared.language) {
            return Ok(());
        }
        if declared.entrypoint != declared.runner() {
            return Err(BAD);
        }
        let script = manifest::read_bounded(
            &folder.join(declared.runner()),
            manifest::SCRIPT_BYTES,
            &mut self.remaining,
        )?;
        let tool = Snapshot::new(declared, yaml, script)?;
        let m = tool.manifest;
        let relative = folder
            .strip_prefix(self.root)
            .map_err(|_| BAD)?
            .to_str()
            .ok_or(BAD)?;
        let source = if relative.is_empty() {
            ".".into()
        } else {
            relative.replace('\\', "/")
        };
        let items = self.groups[&m.language].as_array_mut().ok_or(BAD)?;
        items.push(
            json!({"language":m.language,"id":m.id,"name":m.name,"version":m.version,
            "description":m.description,"dependencies":m.dependencies,"entrypoint":m.entrypoint,
            "status":"ready","source_path":source,"digest":tool.digest}),
        );
        Ok(())
    }

    fn visit(&mut self, folder: &Path, depth: usize) -> Result<()> {
        self.dirs += 1;
        if self.dirs > DIRS {
            return Err(LIMIT);
        }
        if manifest::checked_dir(folder).is_err() {
            self.skipped += 1;
            return Ok(());
        }
        match fs::symlink_metadata(folder.join("tool.yaml")) {
            Ok(_) => {
                self.manifests += 1;
                if self.manifests > CANDIDATES {
                    return Err(LIMIT);
                }
                if self.candidate(folder).is_err() {
                    if self.remaining == 0 {
                        return Err(LIMIT);
                    }
                    self.rejected += 1;
                }
                return Ok(());
            }
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(_) => {
                self.skipped += 1;
                return Ok(());
            }
        }
        let dir = match fs::read_dir(folder) {
            Ok(dir) => dir,
            Err(_) if depth == 0 => return Err(BAD),
            Err(_) => {
                self.skipped += 1;
                return Ok(());
            }
        };
        let mut children: Vec<PathBuf> = Vec::new();
        for row in dir {
            self.entries += 1;
            if self.entries > ENTRIES {
                return Err(LIMIT);
            }
            let Ok(entry) = row else {
                self.skipped += 1;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                self.skipped += 1;
                continue;
            };
            if kind.is_symlink() {
                self.skipped += 1;
                continue;
            }
            if !kind.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if depth == DEPTH
                || !name
                    .to_str()
                    .is_some_and(|s| !s.starts_with('.') && manifest::source_name(s))
                || entry.path().as_os_str().len() > 4096
            {
                self.skipped += 1;
                continue;
            }
            children.push(entry.path());
        }
        children.sort_unstable();
        for child in children {
            self.visit(&child, depth + 1)?;
        }
        Ok(())
    }
}

/// Only explicitly selected local directories are searchable. Relative candidate
/// paths are for selection only. Import always re-opens and verifies the digest.
pub fn discover(folder: &Path, language: Option<&str>) -> Result<Value> {
    let groups = match language {
        Some("python") => json!({"python":[]}),
        Some("r") => json!({"r":[]}),
        None => json!({"python":[],"r":[]}),
        _ => return Err(BAD),
    };
    let root = manifest::source_dir(folder)?;
    let mut scan = Search {
        language,
        root: &root,
        groups,
        dirs: 0,
        entries: 0,
        manifests: 0,
        rejected: 0,
        skipped: 0,
        remaining: BYTES,
    };
    scan.visit(&root, 0)?;
    scan.groups["discovery"] = json!({"max_depth":DEPTH,"manifests":scan.manifests,
        "rejected":scan.rejected,"skipped":scan.skipped,"read_only":true,
        "executed":false,"imported":false});
    Ok(scan.groups)
}
