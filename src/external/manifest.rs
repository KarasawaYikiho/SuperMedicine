use super::{BAD, Result};
use crate::{checksum::sha256, research::sensitive_input};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::Read,
    path::{Component, Path, PathBuf},
};

pub(super) const MANIFEST_BYTES: usize = 256 * 1024;
pub(super) const SCRIPT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Manifest {
    pub id: String,
    pub language: String,
    pub name: String,
    pub description: String,
    pub entrypoint: String,
    pub dependencies: Vec<String>,
    pub inputs: Vec<Field>,
    pub outputs: Vec<Field>,
    pub version: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Field {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

pub(super) struct Snapshot {
    pub manifest: Manifest,
    pub yaml: Vec<u8>,
    pub script: Vec<u8>,
    pub digest: String,
}

pub(super) fn linked(meta: &fs::Metadata) -> bool {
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

// No recursion through the source tree. Only the named manifest and one
// self-contained runner can enter a snapshot. Ignore adjacent personal files.
pub(super) fn read_file(path: &Path, max: usize) -> Result<Vec<u8>> {
    let mut left = max;
    read_bounded(path, max, &mut left)
}

pub(super) fn read_bounded(path: &Path, max: usize, left: &mut usize) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path).map_err(|_| BAD)?;
    if linked(&meta) || !meta.is_file() || meta.len() == 0 || meta.len() > max as u64 {
        return Err(BAD);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000).share_mode(1);
    }
    let file = options.open(path).map_err(|_| BAD)?;
    let actual = file.metadata().map_err(|_| BAD)?;
    if !actual.is_file() || linked(&actual) || actual.len() != meta.len() {
        return Err(BAD);
    }
    #[cfg(windows)]
    if winapi_util::file::information(&file)
        .map_err(|_| BAD)?
        .number_of_links()
        != 1
    {
        return Err(BAD);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if actual.nlink() != 1 || (actual.dev(), actual.ino()) != (meta.dev(), meta.ino()) {
            return Err(BAD);
        }
    }
    // Charge even failed or malformed candidates against the same scan.
    let size = actual.len() as usize;
    if size > *left {
        *left = 0;
        return Err(BAD);
    }
    *left -= size;
    let mut bytes = Vec::new();
    (&file)
        .take(actual.len())
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() != size || file.metadata().map_err(|_| BAD)?.len() != actual.len() {
        return Err(BAD);
    }
    Ok(bytes)
}

pub(super) fn checked_dir(dir: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(dir).map_err(|_| BAD)?;
    if !meta.is_dir() || linked(&meta) {
        return Err(BAD);
    }
    Ok(())
}

pub(super) fn source_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default().trim_end();
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*~".contains(c))
        && !sensitive_input(name)
        && !matches!(
            lower.as_str(),
            ".git"
                | ".svn"
                | ".hg"
                | ".ssh"
                | ".gnupg"
                | ".aws"
                | ".azure"
                | ".kube"
                | ".config"
                | ".codex"
                | ".env"
                | ".netrc"
                | ".docker"
                | "__pycache__"
                | "node_modules"
        )
        && !matches!(
            stem,
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "conin$"
                | "conout$"
                | "secrets"
                | "secret"
                | "credentials"
                | "auth"
                | "id_rsa"
                | "id_ed25519"
        )
        && !["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
        })
}

// Validate before path normalization or host access. Check ancestors in order
// so a static link cannot redirect a probe of a later path component.
pub(super) fn source_dir(dir: &Path) -> Result<PathBuf> {
    let raw = dir.to_str().ok_or(BAD)?;
    if raw.is_empty()
        || raw.len() > 4096
        || raw.starts_with("//")
        || raw.starts_with(r"\\")
        || dir.components().any(|part| match part {
            Component::ParentDir => true,
            Component::Prefix(p) => {
                !dir.is_absolute() || !matches!(p.kind(), std::path::Prefix::Disk(_))
            }
            Component::RootDir => !dir.is_absolute(),
            Component::Normal(n) => !n.to_str().is_some_and(source_name),
            Component::CurDir => false,
        })
    {
        return Err(BAD);
    }
    let dir = std::path::absolute(dir).map_err(|_| BAD)?;
    if dir.parent().is_none() || dir.as_os_str().len() > 4096 {
        return Err(BAD);
    }
    let mut path = PathBuf::new();
    for component in dir.components() {
        path.push(component.as_os_str());
        match component {
            Component::Prefix(p) if matches!(p.kind(), std::path::Prefix::Disk(_)) => continue,
            Component::RootDir => (),
            Component::Normal(n) if n.to_str().is_some_and(source_name) => (),
            _ => return Err(BAD),
        }
        checked_dir(&path)?;
    }
    Ok(dir)
}

pub(super) fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(['-', '.'])
        && !name.ends_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn label(text: &str) -> bool {
    text.len() <= 4096 && !sensitive_input(text)
}

pub(super) fn valid_id(id: &str, language: &str) -> bool {
    matches!(language, "python" | "r")
        && !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('-')
        && !id.ends_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Manifest {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MANIFEST_BYTES {
            return Err(BAD);
        }
        let mut m: Self = yaml_serde::from_slice(bytes).map_err(|_| BAD)?;
        // The shared credential screen catches some ordinary descriptions
        // (e.g. "basic execution."). Keep the original bytes in the digest,
        // but withhold flagged prose from the UI instead of weakening checks.
        for description in std::iter::once(&mut m.description).chain(
            m.inputs
                .iter_mut()
                .chain(&mut m.outputs)
                .map(|f| &mut f.description),
        ) {
            if description.len() > 4096 {
                return Err(BAD);
            }
            if sensitive_input(description) {
                *description = "（说明已隐藏）".into();
            }
        }
        let extension = if m.language == "python" { ".py" } else { ".r" };
        let mut names = BTreeSet::new();
        if !valid_id(&m.id, &m.language)
            || ![&m.name, &m.description, &m.version]
                .iter()
                .all(|s| !s.trim().is_empty() && label(s))
            || !m.entrypoint.to_ascii_lowercase().ends_with(extension)
            || m.entrypoint.split('/').count() > 8
            || !m.entrypoint.split('/').all(safe_name)
            || m.dependencies.len() > 128
            || !m.dependencies.iter().all(|dep| safe_name(dep))
            || m.inputs.len() > 64
            || m.outputs.len() > 16
            || !m.inputs.iter().chain(&m.outputs).all(|field| {
                safe_name(&field.name)
                    && !field.name.contains('.')
                    && names.insert(field.name.replace('_', "-"))
                    && label(&field.description)
                    && label(&field.kind)
                    && field.default.as_ref().is_none_or(|v| match v {
                        Value::String(s) => label(s),
                        Value::Number(_) | Value::Bool(_) => true,
                        _ => false,
                    })
            })
        {
            return Err(BAD);
        }
        Ok(m)
    }

    pub(super) fn runner(&self) -> &'static str {
        if self.language == "python" {
            "runner.py"
        } else {
            "runner.R"
        }
    }
}

impl Snapshot {
    pub(super) fn inspect(dir: &Path) -> Result<Self> {
        let dir = source_dir(dir)?;
        let yaml = read_file(&dir.join("tool.yaml"), MANIFEST_BYTES)?;
        let manifest = Manifest::parse(&yaml)?;
        let mut entry = dir;
        let mut parts = manifest.entrypoint.split('/').peekable();
        while let Some(name) = parts.next() {
            if !source_name(name) {
                return Err(BAD);
            }
            entry.push(name);
            if parts.peek().is_some() {
                checked_dir(&entry)?;
            }
        }
        let script = read_file(&entry, SCRIPT_BYTES)?;
        Self::new(manifest, yaml, script)
    }

    pub(super) fn load(yaml: Vec<u8>, script: Vec<u8>) -> Result<Self> {
        Self::new(Manifest::parse(&yaml)?, yaml, script)
    }

    pub(super) fn new(manifest: Manifest, yaml: Vec<u8>, script: Vec<u8>) -> Result<Self> {
        if script.is_empty()
            || script.len() > SCRIPT_BYTES
            || script.contains(&0)
            || std::str::from_utf8(&script).is_err()
        {
            return Err(BAD);
        }
        let digest = sha256(format!("{}:{}", sha256(&yaml), sha256(&script)).as_bytes());
        Ok(Self {
            manifest,
            yaml,
            script,
            digest,
        })
    }
}
