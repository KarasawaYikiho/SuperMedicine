//! The product manifests and the two source-less lock entries use SemVer.
//! The task runner is independently versioned and never ships with the app.
use crate::{Result, local, read, stage};
use regex::Regex;
use serde_json::Value;
use std::{fs, path::Path};
use toml_edit::{DocumentMut, Item, Table};

const APP: &str = "supermedicine";
const UI: &str = "supermedicine-ui";
const START: &str = "<!-- BEGIN GENERATED: release-metadata -->";
const END: &str = "<!-- END GENERATED: release-metadata -->";
const DOWNLOADS: &str = "https://github.com/KarasawaYikiho/SuperMedicine/releases";

fn number(text: &str) -> Result<&str> {
    let mut parts = text.split('.');
    for _ in 0..3 {
        if parts.next().is_none_or(|s| {
            s.parse::<u64>().is_err()
                || !s.bytes().all(|b| b.is_ascii_digit())
                || (s.starts_with('0') && s.len() > 1)
        }) {
            return Err("expected X.Y.Z without leading zeroes".into());
        }
    }
    if parts.next().is_some() {
        return Err("expected X.Y.Z".into());
    }
    Ok(text)
}

pub(crate) fn current(root: &Path) -> Result<String> {
    let doc = read(root, "Cargo.toml")?.parse::<DocumentMut>()?;
    let package = doc
        .get("package")
        .and_then(Item::as_table)
        .ok_or("Cargo.toml: missing [package]")?;
    if package.get("name").and_then(Item::as_str) != Some(APP) {
        return Err("run from the SuperMedicine workspace root".into());
    }
    let version = package
        .get("version")
        .and_then(Item::as_str)
        .and_then(|s| s.strip_suffix("-beta.0"))
        .ok_or("Cargo.toml: expected X.Y.Z-beta.0")?;
    Ok(number(version)?.to_owned())
}

fn set_version(table: &mut Table, desired: &str) -> Result<()> {
    let existing = table
        .get_mut("version")
        .and_then(Item::as_value_mut)
        .ok_or("missing package version")?;
    let old = existing.as_str().ok_or("non-string package version")?;
    if old != desired {
        let decor = existing.decor().clone();
        *existing = toml_edit::Value::from(desired);
        *existing.decor_mut() = decor;
    }
    Ok(())
}
fn manifest(text: &str, name: &str, desired: &str) -> Result<String> {
    let mut doc = text.parse::<DocumentMut>()?;
    let package = doc
        .get_mut("package")
        .and_then(Item::as_table_mut)
        .ok_or("missing [package]")?;
    if package.get("name").and_then(Item::as_str) != Some(name) {
        return Err(format!("expected package {name}").into());
    }
    set_version(package, desired)?;
    Ok(doc.to_string())
}
fn lock(text: &str, desired: &str) -> Result<String> {
    let mut doc = text.parse::<DocumentMut>()?;
    let packages = doc
        .get_mut("package")
        .and_then(Item::as_array_of_tables_mut)
        .ok_or("missing package list")?;
    for name in [APP, UI] {
        let mut entries = packages.iter_mut().filter(|p| {
            !p.contains_key("source") && p.get("name").and_then(Item::as_str) == Some(name)
        });
        let one = entries
            .next()
            .ok_or_else(|| format!("{name}: missing local lock entry"))?;
        if entries.next().is_some() {
            return Err(format!("{name}: duplicate local lock entry").into());
        }
        set_version(one, desired)?;
    }
    Ok(doc.to_string())
}

fn plugin(text: &str, version: &str) -> Result<String> {
    let mut data: Value = serde_json::from_str(text)?;
    if data["name"] != APP || !data["version"].is_string() {
        return Err("invalid OpenCode metadata".into());
    }
    data["version"] = Value::String(version.to_owned());
    // Try only version values. Accept a replacement only if all other values
    // (including nested version fields) remain exactly as before.
    let pattern = Regex::new(r#""version"\s*:\s*"([^"\\]*)""#)?;
    for cap in pattern.captures_iter(text) {
        let mut updated = text.to_owned();
        updated.replace_range(cap.get(1).unwrap().range(), version);
        if serde_json::from_str::<Value>(&updated)? == data {
            return Ok(updated);
        }
    }
    Err("cannot update top-level OpenCode version".into())
}

fn landing(text: &str, chinese: bool, tag: &str) -> Result<String> {
    if text.matches(START).count() != 1 || text.matches(END).count() != 1 {
        return Err("expected one release metadata block".into());
    }
    let (prefix, body) = text.split_once(START).unwrap();
    let (_, suffix) = body
        .split_once(END)
        .ok_or("release metadata markers out of order")?;
    let (title, link) = if chinese {
        ("源码版本", "下载发布包")
    } else {
        ("Source version", "Downloads")
    };
    Ok(format!(
        "{prefix}{START}\n{title} **{tag}** · [{link}]({DOWNLOADS})\n{END}{suffix}"
    ))
}
fn statement(text: &str, prefix: &str, tag: &str) -> Result<String> {
    let re = Regex::new(&format!(
        r"(?m)^{} \*\*[^*\r\n]+\*\*\.$",
        regex::escape(prefix)
    ))?;
    if re.find_iter(text).count() != 1 {
        return Err(format!("expected exactly one '{prefix}' marker").into());
    }
    Ok(re
        .replace(text, format!("{prefix} **{tag}**."))
        .into_owned())
}
fn rewrite(path: &str, text: &str, n: &str) -> Result<String> {
    let semver = format!("{n}-beta.0");
    let tag = format!("Beta{n}");
    let normalized = text.replace("\r\n", "\n");
    let input = normalized.as_str();
    let output = match path {
        "Cargo.toml" => manifest(input, APP, &semver),
        "web-ui/Cargo.toml" => manifest(input, UI, &semver),
        "Cargo.lock" => lock(input, &semver),
        "adapters/opencode/plugin.json" => plugin(input, &semver),
        "README.md" | "README.zh-CN.md" => landing(input, path.contains("zh-CN"), &tag),
        "CHANGELOG.md" => statement(input, "Source version", &tag),
        "SECURITY.md" => statement(input, "This policy applies to", &tag),
        "docs/guides/INSTALL.md" => statement(input, "SuperMedicine", &tag),
        _ => Err("unexpected version mirror".into()),
    }?;
    Ok(if text.contains("\r\n") {
        output.replace('\n', "\r\n")
    } else {
        output
    })
}

const MIRRORS: &[&str] = &[
    "Cargo.toml",
    "web-ui/Cargo.toml",
    "Cargo.lock",
    "adapters/opencode/plugin.json",
    "README.md",
    "README.zh-CN.md",
    "CHANGELOG.md",
    "SECURITY.md",
    "docs/guides/INSTALL.md",
];
pub(crate) fn sync(root: &Path, update: Option<&str>) -> Result<()> {
    let old = current(root)?;
    let target = number(update.unwrap_or(&old))?;
    let mut changed = Vec::new();
    for &file in MIRRORS {
        let text = read(root, file)?;
        let updated = rewrite(file, &text, target).map_err(|e| format!("{file}: {e}"))?;
        if updated != text {
            changed.push((file, text, updated));
        }
    }
    if !changed.is_empty() && update.is_none() {
        return Err(format!(
            "stale version metadata: {}",
            changed.iter().map(|p| p.0).collect::<Vec<_>>().join(", ")
        )
        .into());
    }
    // Prepare every replacement and a backup before changing the first file.
    let mut writes = vec![];
    for (file, original, updated) in &changed {
        let path = local(root, file)?;
        let backup = stage(&path, original)?;
        let replacement = stage(&path, updated)?;
        writes.push((*file, path, original, updated, replacement, backup));
    }
    let mut undo: Vec<(&str, std::path::PathBuf, &str, tempfile::NamedTempFile)> = vec![];
    for (file, path, original, updated, replacement, backup) in writes {
        if let Err(error) = (|| -> Result<()> {
            if fs::read_to_string(&path)? != *original {
                return Err(format!("{file} changed during version sync").into());
            }
            replacement.persist(&path)?;
            Ok(())
        })() {
            let mut failures = vec![];
            for (name, p, expected, backup) in undo.into_iter().rev() {
                if !undo_one(&p, expected, backup) {
                    failures.push(name);
                }
            }
            if !failures.is_empty() {
                return Err(format!("{error}; could not restore {}", failures.join(", ")).into());
            }
            return Err(error);
        }
        undo.push((file, path, updated, backup));
    }
    println!(
        "[INFO]VERSION_SYNCHRONIZED: Beta{target} ({target}-beta.0), {} mirrors updated",
        changed.len()
    );
    Ok(())
}

fn undo_one(path: &Path, expected: &str, file: tempfile::NamedTempFile) -> bool {
    fs::read_to_string(path).is_ok_and(|v| v == expected) && file.persist(path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_beta_contract() {
        for bad in [
            "0.2",
            "v1.2.3",
            "1.2.3b0",
            "Beta1.2.3",
            "1.2.3-beta.0",
            "01.2.3",
            "1.2.3.4",
            "+1.2.3",
            "1.2.3\n",
        ] {
            assert!(number(bad).is_err(), "{bad}");
        }
        assert_eq!(number("0.10.16").unwrap(), "0.10.16");
        assert!(landing("no markers", false, "Beta1.2.3").is_err());
        assert!(landing(&format!("{END}{START}"), false, "Beta1.2.3").is_err());
    }
    #[test]
    fn no_dependency_or_nested_plugin_version_changes() {
        let x = "[[package]]\nname = \"supermedicine\"\nversion = \"1.0.0\"\nsource = \"somewhere\"\n\n[[package]]\nname = \"supermedicine\"\nversion = \"1.0.0\"\n\n[[package]]\nname = \"supermedicine-ui\"\nversion = \"1.0.0\"\n";
        let text = lock(x, "2.0.0-beta.0").unwrap();
        assert_eq!(text.matches("2.0.0-beta.0").count(), 2);
        assert_eq!(text.matches("1.0.0").count(), 1);
        assert!(lock(&format!("{x}{x}"), "2.0.0-beta.0").is_err());
        let meta = r#"{"nested":{"version":"3"},"name":"supermedicine","version":"1"}"#;
        assert_eq!(
            plugin(meta, "2.0.0-beta.0").unwrap(),
            meta.replace("\"1\"", "\"2.0.0-beta.0\"")
        );
    }
}
