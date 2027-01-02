//! Only this command accepts a host path. The shared service receives bytes.
use super::{Error, Result, Value, input, io, json, parse};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::{IsTerminal, Read},
    path::Path,
};
use supermedicine::figure::{FILE_LIMIT, execute};

const INVALID: Error = Error::Invalid("请指定本机普通文件，大小不可超过 1.5 MB。");
fn read(path: &Path) -> Result<Vec<u8>> {
    #[cfg(windows)]
    if path
        .as_os_str()
        .as_encoded_bytes()
        .get(..2)
        .is_some_and(|p| p.iter().all(|b| matches!(b, b'/' | b'\\')))
    {
        return Err(INVALID);
    }
    let meta = fs::symlink_metadata(path).map_err(|_| INVALID)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > FILE_LIMIT as u64 {
        return Err(INVALID);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(INVALID);
        }
    }
    let reader = fs::File::open(path).map_err(|_| INVALID)?;
    if !reader.metadata().map_err(|_| INVALID)?.is_file() {
        return Err(INVALID);
    }
    let mut data = Vec::new();
    reader
        .take(FILE_LIMIT as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| INVALID)?;
    if data.len() as u64 != meta.len() {
        return Err(INVALID);
    }
    Ok(data)
}

pub(super) fn run(action: &str, path: Option<&Path>) -> Result<Value> {
    let Some(path) = path else {
        return execute(action, parse()?);
    };
    let format = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or(INVALID)?
        .to_ascii_lowercase();
    let raw = if io::stdin().is_terminal() {
        String::new()
    } else {
        input(64 * 1024)?
    };
    let mut params = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&raw).map_err(|_| Error::Invalid("请用 JSON 对象指定图表选项。"))?
    };
    if !params.is_object() || params.get("file").is_some() {
        return Err(Error::Invalid("仅能选择一个输入文件。"));
    }
    let data = read(path)?;
    params["file"] = json!({"format":format,"base64":STANDARD.encode(data)});
    execute(action, params)
}
