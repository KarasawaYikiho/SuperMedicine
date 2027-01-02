//! Parse Markdown without running examples or following network links.
use crate::{Result, local, read, version};
use percent_encoding::percent_decode_str;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
    sync::LazyLock,
};

type Paths = BTreeSet<String>;
const ANCHORS: &[&str] = &[
    "product",
    "safety",
    "install",
    "quickstart",
    "documentation",
    "license",
];

pub(super) fn files(root: &Path) -> Result<Paths> {
    if root.join(".git").exists() {
        let mut cmd = Command::new("git");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let out = cmd
            .current_dir(root)
            .args([
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "-z",
            ])
            .output()?;
        if !out.status.success() {
            return Err("git ls-files failed".into());
        }
        let raw = String::from_utf8(out.stdout)?;
        return Ok(raw
            .split('\0')
            .filter(|s| !s.is_empty() && root.join(s).is_file())
            .map(str::to_owned)
            .collect());
    }
    // Source archives do not contain a Git index. Do not traverse runtime
    // data, links, dependency trees or generated build directories.
    fn walk(dir: &Path, base: &str, files: &mut Paths) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "non-UTF-8 repository filename")?;
            if matches!(
                name.to_lowercase().as_str(),
                ".git"
                    | ".supermedicine"
                    | "node_modules"
                    | "target"
                    | "workspaces"
                    | "dist"
                    | "build"
                    | "temp"
                    | "self_evolution"
                    | ".venv"
                    | "__pycache__"
                    | ".pytest_cache"
            ) {
                continue;
            }
            let path = local(dir, &name)?;
            let relative = format!("{base}{name}");
            if path.is_dir() {
                walk(&path, &format!("{relative}/"), files)?;
            } else if path.is_file() {
                files.insert(relative);
            }
        }
        Ok(())
    }
    let mut all = Paths::new();
    walk(root, "", &mut all)?;
    Ok(all)
}

fn examples(text: &str) -> Result<()> {
    let mut fence = None;
    let mut content = String::new();
    for (i, line) in text.lines().enumerate() {
        let s = line.trim_start();
        if let Some((symbol, count, lang, start)) = fence {
            let n = s.chars().take_while(|&c| c == symbol).count();
            if n >= count && s[n..].trim().is_empty() {
                let valid = match lang {
                    "json" => serde_json::from_str::<Value>(&content).is_ok(),
                    "yml" | "yaml" => yaml_serde::from_str::<yaml_serde::Value>(&content).is_ok(),
                    "toml" => content.parse::<toml_edit::DocumentMut>().is_ok(),
                    _ => true,
                };
                if !valid {
                    return Err(format!("invalid {lang} block starting on line {start}").into());
                }
                fence = None;
                content.clear();
            } else {
                content.push_str(line);
                content.push('\n');
            }
        } else if let Some(symbol @ ('\u{60}' | '~')) = s.chars().next() {
            let count = s.chars().take_while(|&c| c == symbol).count();
            if count >= 3 {
                fence = Some((
                    symbol,
                    count,
                    s[count..].split_whitespace().next().unwrap_or(""),
                    i + 1,
                ));
            }
        }
    }
    if let Some((_, _, _, line)) = fence {
        return Err(format!("unclosed fence at line {line}").into());
    }
    Ok(())
}

fn slug(heading: &str) -> String {
    static SYMBOLS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w\s-]").unwrap());
    static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s_]+").unwrap());
    let text = heading.trim().to_lowercase();
    let plain = SYMBOLS.replace_all(&text, "");
    SPACE.replace_all(&plain, "-").trim_matches('-').to_owned()
}

#[derive(Default)]
struct Page {
    ids: Paths,
    links: Vec<String>,
}

fn parse(path: &str, text: &str, history: bool) -> Result<Page> {
    let text = text.replace("\r\n", "\n");
    let mut body = text.as_str();
    if path.starts_with("adapters/") && path != "adapters/README.md" {
        let (metadata, rest) = body
            .strip_prefix("---\n")
            .and_then(|s| s.split_once("\n---\n"))
            .ok_or("missing adapter front matter")?;
        let data: Value = yaml_serde::from_str(metadata)?;
        let has = |k: &str| data[k].as_str().is_some_and(|s| !s.trim().is_empty());
        if !has("description") || !(has("agent_id") || has("name")) {
            return Err("incomplete adapter front matter".into());
        }
        body = rest;
    }
    examples(body)?;
    static HTML_ID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)<a\s+[^>]*?\bid\s*=\s*["']([^"']+)["']"#).unwrap());
    let mut page = Page::default();
    let mut heading = None::<String>;
    let mut headings = Paths::new();
    let mut explicit = Paths::new();
    for event in Parser::new_ext(body, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Start(Tag::Heading { .. }) => heading = Some(String::new()),
            Event::Text(t) | Event::Code(t) => {
                if let Some(h) = &mut heading {
                    h.push_str(&t);
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                let key = slug(&heading.take().unwrap_or_default());
                if !key.is_empty() && !headings.insert(key.clone()) && !history {
                    return Err(format!("duplicate heading #{key}").into());
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                for id in HTML_ID.captures_iter(&html) {
                    if !explicit.insert(id[1].to_owned()) {
                        return Err(format!("duplicate HTML anchor #{}", &id[1]).into());
                    }
                }
            }
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                page.links.push(dest_url.into_string())
            }
            _ => (),
        }
    }
    if matches!(path, "README.md" | "README.zh-CN.md") {
        for &id in ANCHORS {
            if !explicit.contains(id) {
                return Err(format!("missing README structure anchor #{id}").into());
            }
        }
    }
    page.ids = headings;
    page.ids.extend(explicit);
    Ok(page)
}

fn resolve(source: &str, raw: &str) -> Result<Option<(String, String)>> {
    let lower = raw.to_ascii_lowercase();
    if ["https://", "http://", "mailto:", "tel:"]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        return Ok(None);
    }
    let (address, fragment) = raw.split_once('#').unwrap_or((raw, ""));
    let path = percent_decode_str(address.split('?').next().unwrap_or("")).decode_utf8()?;
    let fragment = percent_decode_str(fragment).decode_utf8()?.into_owned();
    if path.starts_with('/') || path.contains(['\\', ':']) || path.chars().any(char::is_control) {
        return Err("invalid local URL".into());
    }
    let mut parts = source.split('/').collect::<Vec<_>>();
    if !path.is_empty() {
        parts.pop();
        for part in path.split('/') {
            match part {
                "" | "." => (),
                ".." => {
                    parts.pop().ok_or("link escapes the repository")?;
                }
                _ => parts.push(part),
            }
        }
    }
    let destination = parts.join("/");
    let lower = destination.to_lowercase();
    if lower.starts_with("temp/") || lower.starts_with("docs/archive/") {
        return Err("temporary or archived destination".into());
    }
    Ok(Some((destination, fragment)))
}

pub(super) fn check(root: &Path) -> Result<()> {
    let manifest: Value = yaml_serde::from_str(&read(root, "docs/manifest.yaml")?)?;
    if manifest["schema_version"] != 1 {
        return Err("docs/manifest.yaml: expected schema_version 1".into());
    }
    let files = files(root)?;
    let mut pages = BTreeMap::new();
    let version = version::current(root)?;
    for record in manifest["documents"]
        .as_array()
        .ok_or("docs/manifest.yaml: missing documents")?
    {
        let path = record["path"].as_str().ok_or("invalid document path")?;
        if !path.to_lowercase().ends_with(".md") || !files.contains(path) {
            return Err(format!("docs/manifest.yaml: missing or mis-cased document {path}").into());
        }
        for field in ["audience", "role"] {
            if record[field].as_str().is_none_or(|s| s.trim().is_empty()) {
                return Err(format!("docs/manifest.yaml: missing {field} for {path}").into());
            }
        }
        let text = read(root, path)?;
        if path == "docs/architecture/ARCHITECTURE.md"
            && (text.contains(&format!("{version}-beta.0"))
                || text.contains(&format!("Beta{version}")))
        {
            return Err(format!("{path}: remove the release-specific version").into());
        }
        let history = matches!(
            record["role"].as_str(),
            Some("release-history" | "immutable-history")
        );
        let page = parse(path, &text, history).map_err(|e| format!("{path}: {e}"))?;
        if pages.insert(path, page).is_some() {
            return Err(format!("docs/manifest.yaml: duplicate {path}").into());
        }
    }
    let mut problems = vec![];
    for path in &files {
        if path.to_lowercase().ends_with(".md") && !pages.contains_key(path.as_str()) {
            problems.push(format!("docs/manifest.yaml: unindexed {path}"));
        }
    }
    for (source, page) in &pages {
        for raw in &page.links {
            match resolve(source, raw) {
                Err(e) => problems.push(format!("{source}: {raw}: {e}")),
                Ok(None) => (),
                Ok(Some((target, anchor))) => {
                    if !files.contains(&target) || !local(root, &target)?.is_file() {
                        problems.push(format!("{source}: missing or mis-cased target {raw}"));
                    } else if !anchor.is_empty()
                        && target.to_lowercase().ends_with(".md")
                        && !pages
                            .get(target.as_str())
                            .is_some_and(|p| p.ids.contains(&anchor))
                    {
                        problems.push(format!("{source}: missing anchor {raw}"));
                    }
                }
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n").into());
    }
    println!(
        "[INFO]DOCS_VERIFIED: {} indexed documents and local links verified",
        pages.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_fragments_and_traversal() {
        let resolve_from = |link: &str| resolve("docs/x.md", link);
        for link in [
            "%2e%2e/../x",
            "../Temp/x",
            "../docs/archive/x",
            "C:/x",
            "file:///tmp",
            "/x",
            "%2fetc",
            "../%5Ctest",
        ] {
            assert!(resolve_from(link).is_err(), "{link}");
        }
        assert_eq!(
            resolve_from("../A%20B.md#%E7%AB%A0").unwrap(),
            Some(("A B.md".into(), "章".into()))
        );
        assert_eq!(
            resolve_from("#x").unwrap(),
            Some(("docs/x.md".into(), "x".into()))
        );
        assert!(resolve_from("https://github.com/").unwrap().is_none());
    }
    #[test]
    fn validate_examples_and_ignore_literal_links() {
        let page = parse(
            "doc.md",
            "## 好的 *标题*\n[跳转][x]\n\n[x]: new.md#id\n\n~~~text\n[do not follow](ignored)\n~~~",
            false,
        )
        .unwrap();
        assert!(page.ids.contains("好的-标题"));
        assert_eq!(page.links, ["new.md#id"]);
        assert!(parse("doc.md", "~~~json\ninvalid\n~~~", false).is_err());
        assert!(parse("doc.md", "~~~json\n{}", false).is_err());
        assert!(parse("doc.md", "# One\n## One\n", false).is_err());
        assert!(parse("doc.md", "# One\n## One\n", true).is_ok());
    }
}
