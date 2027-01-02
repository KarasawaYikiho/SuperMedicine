//! Read only archives verified against the workspace lockfile. No extraction,
//! registry requests or toolchain downloads take place during generation.
use crate::{Result, local, read, stage};
use flate2::read::GzDecoder;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::Read,
    path::Path,
    process::Command,
    sync::LazyLock,
};
use toml_edit::DocumentMut;

const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";
const SUPPLEMENT: &str = include_str!("../notices/supplement.txt");
const PIN: &str = "5ff5ac5d96b379f48c96bc86bfc47ba7227c6c98850274dfaf89470dcb017a1c";
const LOADER: &str = "89c6b872783b8f6c3cedbff618adb42082d455c615453ae10cfc753f1e8f25d8";
const WIN: &str = "x86_64-pc-windows-msvc";
const LINUX: &str = "x86_64-unknown-linux-gnu";
const MAC: &str = "aarch64-apple-darwin";
const MAC_INTEL: &str = "x86_64-apple-darwin";
const WEB: &str = "wasm32-unknown-unknown";
const APP: &str = "supermedicine";
const UI: &str = "supermedicine-ui";
const OWN: &[&str] = &[APP, UI, "supermedicine-xtask"];
const MARKER: &str = "\n\nLICENSES AND NOTICES\n\n";
// wasm-tools v1.245.1, commit 76927bf4bdbddf4b15f835c5eddfffbdfe3bdbd5.
// The two 0.245.1 member archives omit all three workspace license files.
const WASM_LICENSES: &[(&str, &str)] = &[
    (
        include_str!("../notices/wasm-tools-LICENSE-APACHE.txt"),
        "a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2",
    ),
    (
        include_str!("../notices/wasm-tools-LICENSE-MIT.txt"),
        "23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3",
    ),
    (
        include_str!("../notices/wasm-tools-LICENSE-Apache-2.0_WITH_LLVM-exception.txt"),
        "268872b9816f90fd8e85db5a28d33f8150ebb8dd016653fb39ef1f94f2686bc5",
    ),
];

type Key = (String, String);
type Graph = BTreeMap<Key, BTreeSet<&'static str>>;
type Texts = BTreeMap<String, usize>;

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn cargo(root: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
        .current_dir(root)
        .args(args)
        .args(["--locked", "--offline", "--color", "never"])
        .output()?;
    if !output.status.success() {
        // Cargo's stderr may include local checkout paths or registry details.
        return Err(format!(
            "cargo {} failed ({}). Run cargo fetch --locked first.",
            args.join(" "),
            output.status
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn tree(
    root: &Path,
    name: &str,
    target: &str,
    desktop: bool,
    build: bool,
) -> Result<BTreeSet<Key>> {
    let kinds = if build {
        "normal,build"
    } else {
        "normal,no-proc-macro"
    };
    let mut flags = vec![
        "tree", "--prefix", "none", "--format", "{p}", "-p", name, "--target", target, "--edges",
        kinds,
    ];
    if !desktop {
        flags.push("--no-default-features");
    }
    let output = cargo(root, &flags)?;
    let mut packages = BTreeSet::new();
    let mut own = false;
    for line in output.lines().filter(|s| !s.is_empty()) {
        let mut fields = line.split_whitespace();
        let dep = fields.next().ok_or("missing tree package")?;
        let version = fields
            .next()
            .and_then(|v| v.strip_prefix('v'))
            .ok_or("unexpected cargo tree entry")?;
        if OWN.contains(&dep) {
            if name != dep {
                return Err(format!("unexpected product dependency: {dep}").into());
            }
            own = true;
        } else {
            packages.insert((dep.to_owned(), version.to_owned()));
        }
    }
    if !own || packages.is_empty() {
        return Err(format!("empty {name} tree for {target}").into());
    }
    Ok(packages)
}

fn graph(root: &Path) -> Result<Graph> {
    let mut inventory = Graph::new();
    for (name, target, desktop, label) in [
        (APP, WIN, true, "windows"),
        (APP, WIN, false, "windows-cli"),
        (APP, LINUX, false, "linux-cli"),
        (APP, MAC, false, "macos-cli"),
        (APP, MAC_INTEL, false, "macos-intel-cli"),
        (UI, WEB, false, "web"),
    ] {
        let runtime = tree(root, name, target, desktop, false)?;
        let all = tree(root, name, target, desktop, true)?;
        if !runtime.is_subset(&all) {
            return Err(format!("inconsistent dependency graph for {target}").into());
        }
        for key in all {
            let activity = if runtime.contains(&key) {
                label
            } else {
                "build"
            };
            inventory.entry(key).or_default().insert(activity);
        }
    }
    Ok(inventory)
}

fn packages(root: &Path) -> Result<BTreeMap<Key, String>> {
    let lock = read(root, "Cargo.lock")?.parse::<DocumentMut>()?;
    let mut packages = BTreeMap::new();
    let entries = lock
        .get("package")
        .and_then(|p| p.as_array_of_tables())
        .ok_or("Cargo.lock: missing package records")?;
    for item in entries {
        let value = |name: &str| {
            item.get(name)
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("Cargo.lock: missing {name}"))
        };
        let name = value("name")?;
        if !item.contains_key("source") && OWN.contains(&name) {
            continue;
        }
        if value("source")? != REGISTRY {
            return Err(format!("unreviewed source for {name}").into());
        }
        let key = (name.to_string(), value("version")?.to_string());
        if packages
            .insert(key, value("checksum")?.to_owned())
            .is_some()
        {
            return Err(format!("ambiguous dependency {name}").into());
        }
    }
    Ok(packages)
}

fn normalized(text: &str) -> Result<String> {
    let content = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    let clean = content.trim();
    if clean.is_empty() || clean.contains(['\0', '\u{fffd}']) {
        return Err("empty or invalid notice text".into());
    }
    Ok(clean.to_string())
}

fn supplement() -> Result<(&'static str, Texts)> {
    if sha(SUPPLEMENT.as_bytes()) != PIN {
        return Err("review the pinned Rust, SDK, WebView2 and PDF notices".into());
    }
    let (stdlib, blocks) = SUPPLEMENT
        .split_once(MARKER)
        .ok_or("missing supplemental notice index")?;
    let re = Regex::new(r"(?m)^\[(\d{3})\]$")?;
    let headers: Vec<_> = re.find_iter(blocks).collect();
    let mut texts = Texts::new();
    for (i, h) in headers.iter().enumerate() {
        let key = h.as_str()[1..4].parse::<usize>()?;
        let end = headers.get(i + 1).map_or(blocks.len(), |m| m.start());
        let text = normalized(&blocks[h.end()..end])?;
        if texts.insert(text, key).is_some() {
            return Err("duplicate supplemental notice".into());
        }
    }
    let ids = texts.values().copied().collect::<BTreeSet<_>>();
    if !(1..=6).all(|id| ids.contains(&id))
        || Regex::new(r"\[(\d{3})\]")?
            .captures_iter(stdlib)
            .any(|c| !ids.contains(&c[1].parse::<usize>().unwrap()))
    {
        return Err("unresolved supplemental notice".into());
    }
    Ok((stdlib, texts))
}

fn additional(name: &str, version: &str, license: &str) -> Result<Vec<usize>> {
    let (expected, refs) = match name {
        "adobe-cmap-parser" => ("0.4.1", vec![3]),
        "type1-encoding-parser" => ("0.1.1", vec![3]),
        "pdf-extract" => ("0.12.1", vec![3, 5, 6]),
        "webview2-com" => ("0.39.1", vec![4]),
        "webview2-com-macros" => ("0.8.1", vec![4]),
        "webview2-com-sys" => ("0.39.1", vec![4, 1, 2]),
        _ => return Ok(vec![]),
    };
    if version != expected || license != "MIT" {
        return Err(format!("review the supplemental licenses for {name} {version}").into());
    }
    Ok(refs)
}

static LICENSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(licen[cs]e|copying|authors|notice|unlicense|copyright|patents)(?:$|[._-])")
        .unwrap()
});

fn scan(
    data: &[u8],
    name: &str,
    checksum: &str,
    license_file: Option<&str>,
) -> Result<BTreeSet<String>> {
    if sha(data) != checksum {
        return Err(format!("archive checksum differs from Cargo.lock for {name}").into());
    }
    let mut files = BTreeSet::new();
    let mut loader = false;
    for entry in tar::Archive::new(GzDecoder::new(data)).entries()? {
        let mut file = entry?;
        if !file.header().entry_type().is_file() {
            continue;
        }
        let path = file.path()?;
        let basename = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("non-UTF-8 archive filename")?;
        if name == "webview2-com-sys" && path.ends_with("x64/WebView2LoaderStatic.lib") {
            let mut bytes = vec![];
            file.read_to_end(&mut bytes)?;
            if sha(&bytes) != LOADER {
                return Err("WebView2 loader differs from reviewed SDK 1.0.3800.47".into());
            }
            loader = true;
        } else if LICENSE.is_match(basename) || license_file.is_some_and(|f| path.ends_with(f)) {
            let mut text = String::new();
            file.read_to_string(&mut text)?;
            files.insert(normalized(&text)?);
        }
    }
    if name == "webview2-com-sys" && !loader {
        return Err("missing WebView2 loader".into());
    }
    Ok(files)
}

fn row(
    key: &Key,
    roles: &BTreeSet<&str>,
    metadata: &Value,
    checksum: &str,
    texts: &mut Texts,
) -> Result<String> {
    let (name, version) = key;
    let license = metadata["license"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("missing license expression")?;
    let manifest = Path::new(
        metadata["manifest_path"]
            .as_str()
            .ok_or("missing Cargo manifest path")?,
    );
    let index = manifest
        .ancestors()
        .nth(2)
        .ok_or("missing registry index path")?;
    let registry = index.ancestors().nth(2).ok_or("missing registry path")?;
    let filename = format!("{name}-{version}.crate");
    let archive = registry
        .join("cache")
        .join(index.file_name().ok_or("unknown registry")?)
        .join(&filename);
    let data =
        fs::read(&archive).map_err(|_| format!("missing {filename}, run cargo fetch --locked"))?;
    let mut files = scan(&data, name, checksum, metadata["license_file"].as_str())?;
    if matches!(name.as_str(), "wasmparser" | "wasm-encoder") {
        if version != "0.245.1" || license != "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"
        {
            return Err("review upstream wasm-tools archive licenses".into());
        }
        for &(text, hash) in WASM_LICENSES {
            if sha(text.as_bytes()) != hash {
                return Err("unexpected wasm-tools notice digest".into());
            }
            files.insert(normalized(text)?);
        }
    }
    let mut refs = additional(name, version, license)?;
    for text in files {
        let next = texts.values().max().copied().unwrap_or_default() + 1;
        let id = *texts.entry(text).or_insert(next);
        if !refs.contains(&id) {
            refs.push(id);
        }
    }
    if refs.is_empty() {
        return Err("no license or notice text found".into());
    }
    let labels = roles.iter().copied().collect::<Vec<_>>().join(", ");
    let numbers = refs
        .iter()
        .map(|n| format!("[{n:03}]"))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(format!(
        "{name} {version}  {license}  {numbers}\n  {labels}\n  https://static.crates.io/crates/{name}/{filename}"
    ))
}

fn generate(root: &Path) -> Result<String> {
    let (stdlib, mut texts) = supplement()?;
    let dependencies = graph(root)?;
    let lock = packages(root)?;
    let metadata: Value =
        serde_json::from_str(&cargo(root, &["metadata", "--format-version", "1"])?)?;
    let mut packages = BTreeMap::new();
    for p in metadata["packages"]
        .as_array()
        .ok_or("invalid cargo metadata")?
    {
        if p["source"] != REGISTRY {
            continue;
        }
        let key = (
            p["name"].as_str().ok_or("package name")?.to_owned(),
            p["version"].as_str().ok_or("package version")?.to_owned(),
        );
        if packages.insert(key, p).is_some() {
            return Err("ambiguous package identity".into());
        }
    }
    let mut rows = vec![];
    let mut errors = vec![];
    for (key, roles) in &dependencies {
        let package = packages
            .get(key)
            .ok_or_else(|| format!("missing registry metadata for {key:?}"))?;
        let checksum = lock
            .get(key)
            .ok_or_else(|| format!("unlocked dependency {key:?}"))?;
        match row(key, roles, package, checksum, &mut texts) {
            Ok(record) => rows.push(record),
            Err(e) => errors.push(format!("{} {}: {e}", key.0, key.1)),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    let header = format!(
        "SuperMedicine | Third-party notices

Locked third-party Cargo packages: {}. Each entry provides its license,
notice references, dependency roles and unmodified source archive.
windows: {WIN}, desktop enabled
windows-cli: {WIN}, no default features
linux-cli: {LINUX}, no default features
macos-cli: {MAC}, no default features
macos-intel-cli: {MAC_INTEL}, no default features
web: {WEB}, supermedicine-ui
build: a build dependency or procedural macro outside the normal runtime
graph for at least one target. This includes the WebAssembly binding generator.
The inventory excludes development-only dependencies and maintenance tooling.

The option-ext source is available under MPL-2.0 at its archive link below.
Bundled SQLite is in the public domain (https://sqlite.org/copyright.html).
The MIT text for adobe-cmap-parser, pdf-extract and type1-encoding-parser
follows their Cargo manifests and the SPDX MIT template. The pdf-extract
notices include Adobe Glyph List and Apache PDFBox attributions.
The webview2-com family uses the webview2-rs repository license. Its loader
also carries the Microsoft.Web.WebView2 1.0.3800.47 SDK license and notices.
The Bytecode Alliance wasm-tools licenses for wasmparser (Yury Delendik)
and wasm-encoder (Nick Fitzgerald) come from the matching source revision:
https://github.com/bytecodealliance/wasm-tools/tree/76927bf4bdbddf4b15f835c5eddfffbdfe3bdbd5

Generated by supermedicine-xtask notices from verified local archives.
Identical license texts are listed once after whitespace normalization.",
        rows.len()
    );
    let ordered: BTreeMap<_, _> = texts.into_iter().map(|(text, id)| (id, text)).collect();
    let sections = ordered
        .into_iter()
        .map(|(id, text)| format!("[{id:03}]\n{text}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(format!(
        "{header}\n\n{}\n\n{stdlib}{MARKER}{sections}\n",
        rows.join("\n\n")
    ))
}
pub(crate) fn run(root: &Path, check: bool) -> Result<()> {
    let path = local(root, "NATIVE_NOTICES.txt")?;
    let text = generate(root)?;
    if fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
        if check {
            return Err("NATIVE_NOTICES.txt is stale. Run supermedicine-xtask notices.".into());
        }
        stage(&path, &text)?.persist(&path)?;
    }
    println!(
        "[INFO]NOTICES_VERIFIED: NATIVE_NOTICES.txt  {}",
        sha(text.as_bytes())
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewed_sources_and_archive_integrity_are_enforced() {
        let (stdlib, notices) = supplement().unwrap();
        assert!(stdlib.starts_with("Rust 1.101.0 standard library"));
        assert!(notices.values().any(|id| *id == 1));
        for &(text, digest) in WASM_LICENSES {
            assert_eq!(sha(text.as_bytes()), digest);
        }
        assert!(scan(b"tampered", "fixture", "wrong", None).is_err());
        assert!(additional("pdf-extract", "0.12.2", "MIT").is_err());
        assert_eq!(
            additional("webview2-com-sys", "0.39.1", "MIT").unwrap(),
            [4, 1, 2]
        );
        assert_eq!(
            normalized("\u{feff}License  \r\nline\r\n").unwrap(),
            "License\nline"
        );
    }
}
