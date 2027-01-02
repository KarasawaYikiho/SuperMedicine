//! Restricted local text operations. Every search hit and write target goes
//! through the same component, alias, file type and size checks.
use super::{DENIED, Failure, INVALID, IO, LIMIT, MAX_BYTES, OUTSIDE, Options, Outcome, safe_text};
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};
use std::{
    fs::{self, File, Metadata},
    io::{ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;

const CHANGED: Failure = Failure("error", "file_changed", "文件在处理期间发生变化，未保存。");
const BAD_EDIT: Failure = Failure(
    "error",
    "edit_conflict",
    "原文不存在或匹配多次，请提供更多上下文或明确全部替换。",
);

fn inspect(path: &Path) -> Outcome<Option<Metadata>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(IO),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(OUTSIDE);
        }
    }
    if metadata.is_symlink() || !(metadata.is_file() || metadata.is_dir()) {
        return Err(OUTSIDE);
    }
    Ok(Some(metadata))
}

pub(super) fn root(options: &Options) -> Outcome<PathBuf> {
    let path = options.project_dir.as_deref().ok_or(DENIED)?;
    if !path.is_absolute()
        || path.parent().is_none()
        || path.components().any(|part| part == Component::ParentDir)
    {
        return Err(OUTSIDE);
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return Err(OUTSIDE);
        }
    }
    for ancestor in path.ancestors() {
        if !inspect(ancestor)?.is_some_and(|m| m.is_dir()) {
            return Err(OUTSIDE);
        }
    }
    let canonical = path.canonicalize().map_err(|_| IO)?;
    if canonical.parent().is_none() {
        return Err(OUTSIDE);
    }
    Ok(canonical)
}

fn name_allowed(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default().trim_end();
    let device = matches!(stem, "con" | "conin$" | "conout$" | "prn" | "aux" | "nul")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n));
    !device
        && !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*~".contains(c))
        && !matches!(
            lower.as_str(),
            "credentials" | "id_rsa" | "id_ed25519" | "secrets" | "config.json" | "auth.json"
        )
        && ![
            ".yaml", ".yml", ".jsonl", ".env", ".pem", ".pfx", ".key", ".db", ".sqlite",
            ".sqlite3", ".exe", ".dll", ".cmd", ".bat", ".ps1", ".lnk",
        ]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

fn resolve(root: &Path, options: &Options, path: &Path) -> Outcome<PathBuf> {
    let relative = if path.is_absolute() {
        path.strip_prefix(root)
            .or_else(|_| path.strip_prefix(options.project_dir.as_deref().unwrap_or(root)))
            .map_err(|_| OUTSIDE)?
    } else {
        path
    };
    let mut candidate = root.to_owned();
    for part in relative.components() {
        match part {
            Component::CurDir => continue,
            Component::Normal(name) if name.to_str().is_some_and(name_allowed) => {
                candidate.push(name)
            }
            _ => return Err(OUTSIDE),
        }
        inspect(&candidate)?;
    }
    Ok(candidate)
}

pub(super) fn workdir(options: &Options, params: &Value) -> Outcome<PathBuf> {
    let root = root(options)?;
    let path = resolve(&root, options, Path::new(field(params, "workdir", ".")?))?;
    if !inspect(&path)?.is_some_and(|m| m.is_dir()) {
        return Err(OUTSIDE);
    }
    Ok(path)
}

fn open(path: &Path) -> Outcome<File> {
    let meta = inspect(path)?.ok_or(IO)?;
    if !meta.is_file() {
        return Err(OUTSIDE);
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(LIMIT);
    }
    let file = File::open(path).map_err(|_| IO)?;
    #[cfg(windows)]
    if winapi_util::file::information(&file)
        .map_err(|_| IO)?
        .number_of_links()
        != 1
    {
        return Err(OUTSIDE);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata().map_err(|_| IO)?.nlink() != 1 {
            return Err(OUTSIDE);
        }
    }
    Ok(file)
}

fn read(path: &Path) -> Outcome<Vec<u8>> {
    let mut data = Vec::new();
    open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| IO)?;
    if data.len() > MAX_BYTES {
        return Err(LIMIT);
    }
    if data.contains(&0) {
        return Err(INVALID);
    }
    Ok(data)
}

fn field<'a>(params: &'a Value, key: &str, default: &'a str) -> Outcome<&'a str> {
    params
        .get(key)
        .map(|v| v.as_str().ok_or(INVALID))
        .unwrap_or(Ok(default))
}

fn show(path: &Path, params: &Value) -> Outcome<Value> {
    let number = |name: &str, default: usize| -> Outcome<usize> {
        params
            .get(name)
            .map(|v| {
                v.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or(INVALID)
            })
            .unwrap_or(Ok(default))
    };
    let offset = number("offset", 0)?.saturating_sub(1);
    let limit = number("limit", usize::MAX)?;
    let data = read(path)?;
    let text = String::from_utf8(data)
        .unwrap_or_else(|error| error.into_bytes().into_iter().map(char::from).collect());
    if super::sensitive(&text) {
        return Ok(json!("<redacted>"));
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    Ok(json!(safe_text(
        &text
            .lines()
            .skip(offset)
            .take(limit)
            .collect::<Vec<_>>()
            .join("\n")
    )))
}

fn newline(text: &str) -> Option<&'static str> {
    let index = text.find(['\r', '\n'])?;
    Some(if text[index..].starts_with("\r\n") {
        "\r\n"
    } else if text.as_bytes()[index] == b'\r' {
        "\r"
    } else {
        "\n"
    })
}

fn edit(original: &[u8], params: &Value) -> Outcome<String> {
    let old = field(params, "oldString", "")?;
    let replacement = params["newString"].as_str().ok_or(INVALID)?;
    let all = params
        .get("replaceAll")
        .map(|v| v.as_bool().ok_or(INVALID))
        .transpose()?
        .unwrap_or(false);
    let text = std::str::from_utf8(original).map_err(|_| INVALID)?;
    if old.is_empty() {
        return Err(INVALID);
    }
    let normalize = |s: &str| s.replace("\r\n", "\n").replace('\r', "\n");
    let old = normalize(old);
    let replacement = normalize(replacement);
    let normalized = normalize(text);
    // Map LF-normalized byte boundaries to the original bytes. Untouched
    // regions keep their line endings even in a mixed CRLF/LF document.
    let mut positions = Vec::with_capacity(normalized.len() + 1);
    for (i, b) in text.bytes().enumerate() {
        if b != b'\n' || i == 0 || text.as_bytes()[i - 1] != b'\r' {
            positions.push(i)
        }
    }
    positions.push(text.len());
    let default = newline(text).unwrap_or("\n");
    let mut output = String::new();
    let mut next = 0;
    for (index, _) in normalized.match_indices(&old) {
        if next != 0 && !all {
            return Err(BAD_EDIT);
        }
        let start = positions[index];
        let end = positions[index + old.len()];
        let ending = newline(&text[start..end]).unwrap_or(default);
        output.push_str(&text[next..start]);
        output.push_str(&replacement.replace('\n', ending));
        if output.len() > MAX_BYTES {
            return Err(LIMIT);
        }
        next = end;
    }
    if next == 0 {
        return Err(BAD_EDIT);
    }
    output.push_str(&text[next..]);
    Ok(output)
}

fn save(
    root: &Path,
    options: &Options,
    path: &Path,
    original: Option<&[u8]>,
    content: &str,
) -> Outcome<Value> {
    if content.len() > MAX_BYTES {
        return Err(LIMIT);
    }
    if content.contains('\0') {
        return Err(INVALID);
    }
    let parent = path.parent().ok_or(OUTSIDE)?;
    fs::create_dir_all(parent).map_err(|_| IO)?;
    resolve(root, options, path)?;
    let mut temp = NamedTempFile::new_in(parent).map_err(|_| IO)?;
    temp.write_all(content.as_bytes()).map_err(|_| IO)?;
    temp.as_file().sync_all().map_err(|_| IO)?;
    resolve(root, options, path)?;
    if let Some(expected) = original {
        if read(path)?.as_slice() != expected {
            return Err(CHANGED);
        }
        let permissions = fs::metadata(path).map_err(|_| IO)?.permissions();
        if permissions.readonly() {
            return Err(DENIED);
        }
        temp.as_file()
            .set_permissions(permissions)
            .map_err(|_| IO)?;
        temp.persist(path).map_err(|_| IO)?;
    } else {
        temp.persist_noclobber(path).map_err(|_| CHANGED)?;
    }
    Ok(json!({"bytes":content.len(),"created":original.is_none()}))
}

pub(super) fn tool(options: &Options, tool: &str, params: &Value) -> Outcome<Value> {
    let mutation = matches!(tool, "write" | "edit");
    if (mutation && options.allow_write.is_none()) || (!mutation && !options.allow_read) {
        return Err(DENIED);
    }
    let root = root(options)?;
    if matches!(tool, "glob" | "grep") {
        let base = resolve(&root, options, Path::new(field(params, "path", ".")?))?;
        return search(&base, tool, params);
    }
    let requested = Path::new(params["filePath"].as_str().ok_or(INVALID)?);
    let path = resolve(&root, options, requested)?;
    if path == root {
        return Err(OUTSIDE);
    }
    if !mutation {
        return show(&path, params);
    }
    let authorized = resolve(
        &root,
        options,
        options.allow_write.as_deref().ok_or(DENIED)?,
    )?;
    if authorized != path {
        return Err(DENIED);
    }
    let original = inspect(&path)?.map(|_| read(&path)).transpose()?;
    let content = if tool == "edit" {
        edit(original.as_deref().ok_or(IO)?, params)?
    } else {
        params["content"].as_str().ok_or(INVALID)?.to_owned()
    };
    save(&root, options, &path, original.as_deref(), &content)
}

fn regex(input: &str) -> Outcome<Regex> {
    if input.is_empty() || input.len() > 1024 {
        return Err(INVALID);
    }
    RegexBuilder::new(input)
        .size_limit(MAX_BYTES)
        .dfa_size_limit(MAX_BYTES)
        .build()
        .map_err(|_| INVALID)
}

fn glob(pattern: &str) -> Outcome<Regex> {
    if pattern.is_empty()
        || pattern.len() > 256
        || pattern.starts_with(['/', '\\'])
        || pattern.contains([':', '\\'])
        || pattern.split('/').any(|segment| segment == "..")
    {
        return Err(INVALID);
    }
    let mut expr = String::from("^(?:.*/)?");
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.next_if_eq(&'*').is_some() => {
                if chars.next_if_eq(&'/').is_some() {
                    expr.push_str("(?:.*/)?")
                } else {
                    expr.push_str(".*")
                }
            }
            '*' => expr.push_str("[^/]*"),
            '?' => expr.push_str("[^/]"),
            _ => expr.push_str(&regex::escape(&c.to_string())),
        }
    }
    regex(&(expr + "$"))
}

fn search(base: &Path, tool: &str, params: &Value) -> Outcome<Value> {
    if !inspect(base)?.is_some_and(|m| m.is_dir()) {
        return Err(OUTSIDE);
    }
    let (filter, query, limit) = if tool == "glob" {
        (glob(field(params, "pattern", "**/*")?)?, None, 200)
    } else {
        (
            glob(field(params, "include", "*")?)?,
            Some(regex(field(params, "pattern", "")?)?),
            100,
        )
    };
    let mut stack = vec![base.to_owned()];
    let mut results = Vec::new();
    let mut visited = 0;
    let mut bytes = 0;
    while let Some(dir) = stack.pop() {
        if !inspect(&dir)?.is_some_and(|m| m.is_dir()) {
            return Err(OUTSIDE);
        }
        let mut entries = fs::read_dir(&dir)
            .map_err(|_| IO)?
            .take(4097)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| IO)?;
        visited += entries.len();
        if visited > 4096 {
            return Err(LIMIT);
        }
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if !entry.file_name().to_str().is_some_and(name_allowed) {
                continue;
            }
            let path = entry.path();
            let Ok(Some(meta)) = inspect(&path) else {
                continue;
            };
            let label = path
                .strip_prefix(base)
                .map_err(|_| OUTSIDE)?
                .to_string_lossy()
                .replace('\\', "/");
            if meta.is_dir() {
                stack.push(path.clone());
            }
            if !filter.is_match(&label) {
                continue;
            }
            if let Some(query) = &query {
                if !meta.is_file() {
                    continue;
                }
                let Ok(data) = read(&path) else { continue };
                bytes += data.len();
                if bytes > 16 * MAX_BYTES {
                    return Err(LIMIT);
                }
                let Ok(text) = std::str::from_utf8(&data) else {
                    continue;
                };
                if super::sensitive(text) {
                    continue;
                }
                for (i, line) in text.lines().enumerate() {
                    if query.is_match(line) {
                        let snippet = safe_text(line).chars().take(120).collect::<String>();
                        results.push(format!("{label}:{}: {snippet}", i + 1));
                        if results.len() == limit {
                            break;
                        }
                    }
                }
            } else if meta.is_dir() || open(&path).is_ok() {
                results.push(label)
            }
            if results.len() == limit {
                return Ok(json!(safe_text(&results.join("\n"))));
            }
        }
    }
    Ok(json!(safe_text(&results.join("\n"))))
}
