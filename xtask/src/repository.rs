//! Keep application code in Rust and imported tools separate from the host.
//! Check the release inputs as files, without calling any interpreter.
use crate::{Result, docs, local, read};
use regex::Regex;
use serde_json::Value;
use std::{collections::BTreeSet, path::Path, sync::LazyLock};

fn tool_path(path: &str) -> Option<(&str, &str)> {
    let (dir, file) = path.strip_prefix("external-tools/")?.split_once('/')?;
    if dir.is_empty()
        || !dir
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        || !matches!(file, "tool.yaml" | "runner.py" | "runner.R" | "README.md")
    {
        return None;
    }
    Some((dir, file))
}

fn kind(path: &str) -> Result<bool> {
    let folded = path.to_ascii_lowercase();
    if folded.split('/').any(|s| {
        matches!(
            s,
            ".supermedicine"
                | "workspaces"
                | ".agents"
                | ".codex"
                | "__pycache__"
                | "node_modules"
                | "temp"
                | "release-artifacts"
                | "target"
                | "dist"
                | "build"
                | ".venv"
                | ".env"
                | ".git"
                | ".cache"
                | ".idea"
                | ".vscode"
        ) || s.starts_with(".env.")
    }) {
        return Err("local data and generated files cannot be distributed".into());
    }
    if folded.starts_with("external-tools/") && path != "external-tools/README.md" {
        return tool_path(path)
            .map(|_| true)
            .ok_or_else(|| "unexpected imported tool resource".into());
    }
    if matches!(
        folded.as_str(),
        "license" | ".gitignore" | ".gitattributes" | "cargo.lock"
    ) || folded.ends_with("/.gitattributes")
    {
        return Ok(true);
    }
    match folded.rsplit('.').next().unwrap_or_default() {
        "rs" | "sql" | "md" | "html" | "css" | "toml" | "txt" | "svg" | "json" | "yaml" | "yml" => {
            Ok(true)
        }
        "ico" | "png" | "jpg" | "jpeg" => Ok(false),
        _ => Err("unreviewed file type outside the imported tool directory".into()),
    }
}

fn text(path: &str, body: &str) -> Result<()> {
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?im)\b(?:sk-[a-z0-9_-]{16,}|gh[pousr]_[a-z0-9]{30,}|github_pat_[a-z0-9_]{30,})\b|^\s*-----BEGIN (?:OPENSSH |RSA |EC )?PRIVATE KEY-----\s*$"#
    ).unwrap()
    });
    if body.contains(['\0', '\u{fffd}']) {
        return Err("invalid text encoding".into());
    }
    if SECRET.is_match(body) {
        return Err("possible credential in tracked source".into());
    }
    if path.ends_with(".html") {
        static EXECUTABLE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)<\s*script\b|\son[a-z]+\s*=|javascript\s*:").unwrap()
        });
        let without_loader = body.replace(
            r#"<script type="module" src="/static/start.mjs"></script>"#,
            "",
        );
        if EXECUTABLE.is_match(&without_loader) {
            return Err("HTML must load only the generated WebAssembly bootstrap".into());
        }
    }
    Ok(())
}

pub(super) fn check(root: &Path) -> Result<()> {
    let files = docs::files(root)?;
    let mut tools = BTreeSet::new();
    let mut names = BTreeSet::new();
    for path in &files {
        if !names.insert(path.to_lowercase()) {
            return Err(format!("case-insensitive filename collision: {path}").into());
        }
        local(root, path)?;
        if kind(path).map_err(|e| format!("{path}: {e}"))? {
            let body = read(root, path)?;
            text(path, &body).map_err(|e| format!("{path}: {e}"))?;
        }
        if let Some((id, _)) = tool_path(path) {
            tools.insert(id);
        }
    }
    let mut ids = BTreeSet::new();
    for tool in &tools {
        let dir = format!("external-tools/{tool}");
        let metadata: Value = yaml_serde::from_str(&read(root, &format!("{dir}/tool.yaml"))?)?;
        let runner = match metadata["language"].as_str() {
            Some("python") => "runner.py",
            Some("r") => "runner.R",
            _ => return Err(format!("{dir}: unsupported interpreter").into()),
        };
        let id = metadata["id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("{dir}: missing tool ID"))?;
        if !ids.insert(id.to_owned())
            || metadata["entrypoint"] != runner
            || !files.contains(&format!("{dir}/{runner}"))
            || !files.contains(&format!("{dir}/README.md"))
            || files.contains(&format!(
                "{dir}/{}",
                if runner == "runner.R" {
                    "runner.py"
                } else {
                    "runner.R"
                }
            ))
        {
            return Err(format!(
                "{dir}: expected a unique tool, its documented entry point and a guide"
            )
            .into());
        }
    }
    println!(
        "[INFO]REPOSITORY_VERIFIED: {} sources and resources, {} imported tools",
        files.len(),
        tools.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_code_must_be_an_importable_tool() {
        for name in [
            "src/app.py",
            "app.ts",
            "static/legacy.mjs",
            "app.exe",
            "core/runner.R",
            "external-tools/lib/helper.py",
            "external-tools/foo/dev/main.py",
            "external-tools/foo/runner.js",
            "Temp/test.rs",
            ".supermedicine/config.yaml",
            "workspaces/example/data.txt",
            ".env.private",
            "src/tmp.sqlite3",
        ] {
            assert!(kind(name).is_err(), "{name}");
        }
        for name in [
            "src/main.rs",
            "web-ui/assets/page.html",
            "external-tools/demo/runner.R",
            "external-tools/chart/runner.py",
        ] {
            assert!(kind(name).unwrap(), "{name}");
        }
    }
    #[test]
    fn local_html_and_source_text_do_not_embed_executable_logic_or_keys() {
        for markup in [
            "<button onclick='run()'>",
            "<SCRIPT src='other'></SCRIPT>",
            r#"<a href="javascript:call()">"#,
        ] {
            assert!(text("index.html", markup).is_err());
        }
        assert!(
            text(
                "index.html",
                r#"<script type="module" src="/static/start.mjs"></script>"#
            )
            .is_ok()
        );
        let token = format!("ghp_{}", "a".repeat(36));
        assert!(text("README.md", &token).is_err());
    }
}
