//! Ship fixed PE entry points and the selected Git blobs, with no traversal
//! of the local checkout. Verification uses the exact same source commit.
use super::{Release, git, hash, hash_file, write_new};
use crate::{Result, local};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::Command,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const BINARIES: [(&str, &str, u16); 5] = [
    ("SuperMedicine.exe", "supermedicine.exe", 3),
    ("SuperMedicineNative.exe", "supermedicine.exe", 3),
    ("SuperMedicineGUI.exe", "supermedicine-gui.exe", 2),
    (
        "SuperMedicineInstaller.exe",
        "supermedicine-installer.exe",
        2,
    ),
    ("supermedicine-adapter.exe", "supermedicine-adapter.exe", 3),
];
const SOURCES: &[&str] = &[
    "LICENSE",
    "NATIVE_NOTICES.txt",
    "THIRD_PARTY_NOTICES.md",
    "README.md",
    "README.zh-CN.md",
    "SECURITY.md",
    "CHANGELOG.md",
    "feature_manifest.json",
    "docs/",
    "adapters/",
    "external-tools/",
    "assets/",
];
const MAX_ITEM: u64 = 180 * 1024 * 1024;
const MAX_TOTAL: u64 = 640 * 1024 * 1024;

pub(super) fn allowed(path: &str) -> bool {
    if !path.is_ascii()
        || path.split('/').any(|p| {
            let stem = p.split('.').next().unwrap_or_default().to_ascii_uppercase();
            p.is_empty()
                || p.starts_with('.')
                || p.ends_with('.')
                || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || ["COM", "LPT"].iter().any(|prefix| {
                    stem.strip_prefix(prefix).is_some_and(|suffix| {
                        suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit()
                    })
                })
                || p.bytes()
                    .any(|b| !b.is_ascii_alphanumeric() && !b"_.-".contains(&b))
        })
    {
        return false;
    }
    if SOURCES.contains(&path) {
        return true;
    }
    let Some((dir, rest)) = path.split_once('/') else {
        return false;
    };
    match dir {
        "docs" => rest.ends_with(".md") || rest == "manifest.yaml",
        "adapters" => rest.ends_with(".md") || rest == "opencode/plugin.json",
        "assets" => matches!(rest, "logo.svg" | "logo.ico" | "logo.jpg"),
        "external-tools" => {
            rest == "README.md"
                || rest.split_once('/').is_some_and(|(_, name)| {
                    matches!(name, "runner.py" | "runner.R" | "tool.yaml" | "README.md")
                })
        }
        _ => false,
    }
}
fn source_files(root: &Path, release: &Release) -> Result<BTreeMap<String, String>> {
    let mut args = vec!["ls-tree", "-r", "-z", "--full-tree", &release.sha, "--"];
    args.extend_from_slice(SOURCES);
    let mut files = BTreeMap::new();
    let mut names = BTreeSet::new();
    for record in std::str::from_utf8(&git(root, &args)?)?
        .split('\0')
        .filter(|s| !s.is_empty())
    {
        let (head, name) = record.split_once('\t').ok_or("invalid tree record")?;
        let oid = head
            .strip_prefix("100644 blob ")
            .or_else(|| head.strip_prefix("100755 blob "))
            .ok_or("linked or unknown source")?;
        if !allowed(name) || !super::is_sha(oid) || !names.insert(name.to_ascii_lowercase()) {
            return Err(format!("unexpected release resource: {name}").into());
        }
        files.insert(name.into(), oid.to_owned());
    }
    for entry in SOURCES {
        if !files
            .keys()
            .any(|key: &String| key == entry || (entry.ends_with('/') && key.starts_with(entry)))
        {
            return Err(format!("missing release source {entry}").into());
        }
    }
    Ok(files)
}
fn blob(root: &Path, oid: &str) -> Result<Vec<u8>> {
    let data = git(root, &["cat-file", "blob", oid])?;
    if data.is_empty() || data.len() > 16 * 1024 * 1024 {
        return Err("invalid release resource size".into());
    }
    Ok(data)
}
pub(super) fn check_pe(data: &[u8], subsystem: u16) -> Result<()> {
    let bad = "invalid Windows x64 application or subsystem";
    let address = data.get(60..64).ok_or(bad)?;
    let base = u32::from_le_bytes(address.try_into()?) as usize;
    let pe = data.get(base..).ok_or(bad)?;
    if !data.starts_with(b"MZ")
        || !pe.starts_with(b"PE\0\0\x64\x86")
        || pe.len() < 94
        || pe[24..26] != 0x20bu16.to_le_bytes()
        || pe[92..94] != subsystem.to_le_bytes()
    {
        return Err(bad.into());
    }
    Ok(())
}
pub(super) fn declaration(digest: &str, release: &Release) -> String {
    format!("{digest}  {}\n", release.archive)
}
fn regular(path: &Path, limit: u64) -> Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > limit {
        return Err("unexpected distribution input".into());
    }
    Ok(meta.len())
}

pub(super) fn build(root: &Path, out: &Path, release: &Release) -> Result<()> {
    let files = source_files(root, release)?;
    let path = out.join(&release.archive);
    let mut zip = ZipWriter::new(File::create_new(&path)?);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, source, subsystem) in BINARIES {
        let exe = local(root, &format!("target/release/{source}"))?;
        regular(&exe, MAX_ITEM)?;
        let data = fs::read(exe)?;
        check_pe(&data, subsystem)?;
        zip.start_file(format!("{}/{name}", release.folder), options)?;
        zip.write_all(&data)?;
    }
    for (name, oid) in files {
        zip.start_file(format!("{}/{name}", release.folder), options)?;
        zip.write_all(&blob(root, &oid)?)?;
    }
    zip.finish()?.sync_all()?;
    write_new(
        &out.join(release.checksum()),
        declaration(&hash_file(&path)?, release).as_bytes(),
    )
}

pub(super) fn verify(
    root: &Path,
    out: &Path,
    release: &Release,
    built_here: bool,
) -> Result<Value> {
    let path = local(out, &release.archive)?;
    let checksum = local(out, &release.checksum())?;
    regular(&path, MAX_TOTAL)?;
    regular(&checksum, 512)?;
    let digest = hash_file(&path)?;
    let receipt = fs::read(&checksum)?;
    if receipt != declaration(&digest, release).as_bytes() {
        return Err("ZIP checksum or name mismatch".into());
    }
    let mut sources = source_files(root, release)?;
    let mut expected: BTreeMap<_, _> = BINARIES
        .into_iter()
        .map(|(name, source, kind)| (name, (source, kind)))
        .collect();
    let mut binaries = BTreeMap::new();
    let mut zip = ZipArchive::new(File::open(&path)?)?;
    if zip.offset() != 0
        || !zip.comment().is_empty()
        || zip.has_duplicate_names()
        || zip.len() != sources.len() + expected.len()
    {
        return Err("invalid archive directory".into());
    }
    zip.validate_header_consistency()?;
    let prefix = format!("{}/", release.folder);
    let mut total = 0;
    let mut members = BTreeSet::new();
    let smoke = if built_here {
        Some(tempfile::tempdir()?)
    } else {
        None
    };
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let full_name = file.name()?;
        if file.name_raw() != full_name.as_bytes()
            || file.is_symlink()
            || !file.is_file()
            || file.encrypted()
            || file.compression() != CompressionMethod::Deflated
            || !(1..=MAX_ITEM).contains(&file.size())
        {
            return Err("not a regular bounded ZIP member".into());
        }
        total += file.size();
        if total > MAX_TOTAL {
            return Err("archive exceeds expanded size limit".into());
        }
        let name = full_name
            .strip_prefix(&prefix)
            .ok_or("unexpected root directory")?
            .to_owned();
        let binary = expected.remove(name.as_str());
        let source = sources.remove(&name);
        if !members.insert(name.clone()) || binary.is_some() == source.is_some() {
            return Err("unrecognized or duplicate release file".into());
        }
        let mut data = Vec::new();
        let size = file.size();
        file.by_ref().take(size + 1).read_to_end(&mut data)?;
        if data.len() as u64 != size {
            return Err("ZIP member size mismatch".into());
        }
        if let Some(oid) = source {
            if blob(root, &oid)? != data {
                return Err(format!("{name} differs from tagged content").into());
            }
        } else if let Some((source, kind)) = binary {
            check_pe(&data, kind)?;
            let actual = hash(&data);
            if built_here
                && actual != hash_file(&local(root, &format!("target/release/{source}"))?)?
            {
                return Err("executable differs from local build".into());
            }
            binaries.insert(name.clone(), actual);
        }
        if let Some(temp) = &smoke {
            // Only materialize a member after its exact Git blob or local
            // executable has matched. The verifier on Linux stays read-only.
            let destination = local(&temp.path().join(&release.folder), &name)?;
            fs::create_dir_all(destination.parent().ok_or("invalid archive path")?)?;
            write_new(&destination, &data)?;
        }
    }
    if !sources.is_empty()
        || !expected.is_empty()
        || binaries["SuperMedicine.exe"] != binaries["SuperMedicineNative.exe"]
    {
        return Err("incomplete release or incompatible CLI alias".into());
    }
    let report = json!({"source_sha":release.sha,"tag":release.tag,"root":release.folder,"archive":release.archive,
        "sha256":digest,"checksum_sha256":hash(&receipt),"binary_sha256":binaries,"members":members});
    let report_path = local(out, "verification.json")?;
    if let Some(dir) = smoke {
        let expected_tools = members
            .iter()
            .filter(|name| name.starts_with("external-tools/") && name.ends_with("/tool.yaml"))
            .count();
        check_programs(
            &dir.path().join(&release.folder),
            expected_tools,
            &release.version,
        )?;
        write_new(&report_path, &serde_json::to_vec_pretty(&report)?)?;
    } else {
        regular(&report_path, 1024 * 1024)?;
        let receipt: Value = serde_json::from_slice(&fs::read(report_path)?)?;
        if receipt != report {
            return Err("verification report does not describe these exact release bytes".into());
        }
    }
    println!(
        "[INFO]ARCHIVE_VERIFIED: {} files, SHA-256 {digest}",
        members.len()
    );
    Ok(report)
}

fn stdout(dir: &Path, name: &str, args: &[&str]) -> Result<Vec<u8>> {
    let mut cmd = Command::new(dir.join(name));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd
        .current_dir(dir)
        .env("SM_DATA_DIR", dir.join("disposable-data"))
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(format!("smoke check failed: {name}").into());
    }
    Ok(output.stdout)
}

fn program(dir: &Path, name: &str, args: &[&str]) -> Result<Value> {
    Ok(serde_json::from_slice(&stdout(dir, name, args)?)?)
}

pub(super) fn matches_version(output: &[u8], expected: &str) -> bool {
    let Ok(text) = std::str::from_utf8(output) else {
        return false;
    };
    let mut parts = text.split_ascii_whitespace();
    parts.next().is_some() && parts.next() == Some(expected) && parts.next().is_none()
}

fn check_programs(dir: &Path, expected_tools: usize, version: &str) -> Result<()> {
    for (name, _, _) in BINARIES {
        if !matches_version(&stdout(dir, name, &["--version"])?, version) {
            return Err(format!("{name} did not report version {version}").into());
        }
    }
    let catalog = program(
        dir,
        "SuperMedicine.exe",
        &["tool", "scan", "--folder", "external-tools"],
    )?;
    let scan = &catalog["discovery"];
    let found = ["python", "r"]
        .iter()
        .map(|key| catalog[*key].as_array().map_or(0, Vec::len))
        .sum::<usize>();
    if expected_tools == 0
        || found != expected_tools
        || scan["manifests"] != expected_tools
        || scan["rejected"] != 0
        || scan["skipped"] != 0
        || scan["imported"] != false
        || scan["executed"] != false
    {
        return Err("extracted tool catalog differs from the reviewed manifests".into());
    }
    for (name, args) in [
        ("SuperMedicine.exe", &["test"][..]),
        ("SuperMedicineGUI.exe", &["--self-test"]),
        ("SuperMedicineInstaller.exe", &["--self-test"]),
    ] {
        let result = program(dir, name, args)?;
        let passed = if name == "SuperMedicineInstaller.exe" {
            result["ok"] == true
        } else {
            result["status"] == "ok"
        };
        if !passed || result["isolated"] != true {
            return Err(format!("invalid self-test response from {name}").into());
        }
    }
    if program(dir, "SuperMedicineNative.exe", &["tui", "--dry-run"])?["runtime"] != "ratatui"
        || program(dir, "supermedicine-adapter.exe", &["list"])?["status"] != "ok"
    {
        return Err("TUI or adapter check failed".into());
    }
    let target = dir.join("安装验证");
    let path = target.to_str().ok_or("invalid installation target")?;
    let run = |args: &[&str]| program(dir, "SuperMedicineInstaller.exe", args);
    if run(&["install", path, "--dry-run"])?["action"] != "install"
        || target.exists()
        || run(&["install", path])?["action"] != "install"
        || run(&["install", path])?["action"] != "unchanged"
    {
        return Err("installer preview or repeated install check failed".into());
    }
    for exe in ["SuperMedicine.exe", "SuperMedicineGUI.exe"] {
        if hash_file(&dir.join(exe))? != hash_file(&target.join(exe))? {
            return Err("installed file checksum differs from release".into());
        }
    }
    let installed = program(&target, "SuperMedicine.exe", &["diagnose"])?;
    let check = &installed["install"];
    if check["ok"] != true || check["mode"] != "installed_desktop" || check["owned"] != true {
        return Err("installed programs failed their registration or resource checks".into());
    }
    let keep = target.join("user-document.txt");
    write_new(&keep, b"preserve")?;
    run(&["uninstall", path, "--confirm"])?;
    if fs::read(keep)? != b"preserve"
        || target.join("SuperMedicine.exe").exists()
        || target.join("SuperMedicineGUI.exe").exists()
    {
        return Err("uninstall scope check failed".into());
    }
    Ok(())
}
