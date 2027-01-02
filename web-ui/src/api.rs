//! Same-origin API client. Bind every workspace request to the instance selected
//! before the first await, including uploads and streamed conversation requests.
use crate::access;
use js_sys::Uint8Array;
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, RequestInit, RequestMode, RequestRedirect, Response};

pub type Reply = Result<Value, JsValue>;

const CONNECTION: &str = "服务连接失败，请检查连接后重试。";
const FORMAT: &str = "返回数据不完整，请重试。";
const STALE: &str = "工作区已更换，请重新选择。";

// Only recognized service errors drive recovery UI. Never infer a state
// transition from localized prose or pass a control code to the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    ContextExpired,
    ModelChanged,
    Busy,
    NoteConflict,
    ExcerptConflict,
}
impl Problem {
    fn parse(data: &Value) -> Option<Self> {
        match data["error"]["code"].as_str()? {
            "context_expired" => Some(Self::ContextExpired),
            "model_changed" => Some(Self::ModelChanged),
            "busy" => Some(Self::Busy),
            "note_changed" | "note_not_found" => Some(Self::NoteConflict),
            "paper_changed" | "paper_not_found" | "page_not_found" | "invalid_selection" => {
                Some(Self::ExcerptConflict)
            }
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::ContextExpired => "SuperMedicineContextExpired",
            Self::ModelChanged => "SuperMedicineModelChanged",
            Self::Busy => "SuperMedicineBusy",
            Self::NoteConflict => "SuperMedicineNoteConflict",
            Self::ExcerptConflict => "SuperMedicineExcerptConflict",
        }
    }
    pub fn matches(self, error: &JsValue) -> bool {
        error
            .dyn_ref::<js_sys::Error>()
            .is_some_and(|e| e.name() == self.name())
    }
}

fn failure(problem: Option<Problem>, text: &str) -> JsValue {
    let text = access::safe_error(text);
    match problem {
        Some(problem) => {
            let error = js_sys::Error::new(text);
            error.set_name(problem.name());
            error.into()
        }
        None => text.into(),
    }
}

pub fn reason(error: &JsValue) -> String {
    if [
        Problem::ContextExpired,
        Problem::ModelChanged,
        Problem::Busy,
        Problem::NoteConflict,
        Problem::ExcerptConflict,
    ]
    .into_iter()
    .any(|p| p.matches(error))
    {
        return error.unchecked_ref::<js_sys::Error>().message().into();
    }
    error
        .as_string()
        .unwrap_or_else(|| "操作失败，请重试。".into())
}

fn message(data: &Value) -> JsValue {
    let text = data["error"]["message"]
        .as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= 512)
        .unwrap_or("请求未完成，请检查输入后重试。");
    failure(Problem::parse(data), text)
}

fn check_path(path: &str) -> Result<(), &'static str> {
    if !path.starts_with("/api/v1/")
        || path.contains(['\\', '#'])
        || path.chars().any(char::is_control)
        || path
            .split('?')
            .next()
            .unwrap_or("")
            .split('/')
            .any(|part| matches!(part, "." | ".."))
    {
        return Err("无效的服务地址。");
    }
    Ok(())
}

// Receiving the headers does not finish a response. A sign-out, expired
// credential or restored tab must also invalidate pending body reads.
struct Incoming {
    response: Response,
    session: u64,
}

async fn fetch(
    method: &str,
    path: &str,
    body: Option<&JsValue>,
    mime: &str,
    stream: bool,
    signal: Option<&AbortSignal>,
    instance: Option<&str>,
) -> Result<Incoming, JsValue> {
    check_path(path)?;
    let options = RequestInit::new();
    options.set_method(method);
    options.set_mode(RequestMode::SameOrigin);
    options.set_redirect(RequestRedirect::Error);
    options.set_signal(signal);
    let headers = web_sys::Headers::new()?;
    headers.set("X-SuperMedicine", "1")?;
    let session = access::authorize(method, path, &headers)?;
    let current = crate::workspace();
    if path != access::VERIFY
        && let Some(token) = instance.or_else(|| current.as_ref().map(|(_, key)| key.as_str()))
    {
        headers.set("X-Workspace-Instance", token)?;
    }
    if stream {
        headers.set("Accept", "application/x-ndjson")?;
    }
    if let Some(content) = body {
        headers.set("Content-Type", mime)?;
        options.set_body(content);
    }
    options.set_headers(&headers);
    let window = web_sys::window().ok_or(CONNECTION)?;
    let response = JsFuture::from(window.fetch_with_str_and_init(path, &options))
        .await
        .map_err(|_| JsValue::from_str(CONNECTION))?
        .dyn_into::<Response>()?;
    access::check_response(session, response.status())?;
    let incoming = Incoming { response, session };
    if !incoming.response.ok() {
        if path == access::VERIFY {
            return Err(CONNECTION.into());
        }
        let error = decode(incoming).await?;
        return Err(message(&error));
    }
    Ok(incoming)
}

async fn decode(Incoming { response, session }: Incoming) -> Reply {
    if response.status() == 204 {
        return Ok(Value::Null);
    }
    let bytes = JsFuture::from(response.array_buffer()?)
        .await
        .map_err(|_| JsValue::from_str(CONNECTION))?;
    access::ensure_current(session)?;
    serde_json::from_slice(&Uint8Array::new(&bytes).to_vec()).map_err(|_| FORMAT.into())
}

pub async fn request(method: &str, path: &str, body: Option<&Value>) -> Reply {
    controlled(method, path, body, None).await
}

fn encode_body(path: &str, data: &Value) -> serde_json::Result<String> {
    use crate::statistics::numeric_json::{MeasurementJson, numeric_tool};
    let numeric = matches!(path, "/api/v1/analysis" | "/api/v1/figure")
        || path
            .strip_prefix("/api/v1/workspaces/")
            .and_then(|tail| tail.split_once('/'))
            .and_then(|(_, route)| route.strip_prefix("tools/rust/"))
            .and_then(|route| route.split_once('/'))
            .is_some_and(|(id, action)| matches!(action, "prepare" | "run") && numeric_tool(id));
    if numeric {
        serde_json::to_string(&MeasurementJson::new(data))
    } else {
        Ok(data.to_string())
    }
}

fn request_body(path: &str, body: Option<&Value>) -> Result<Option<JsValue>, JsValue> {
    body.map(|data| encode_body(path, data).map(|text| JsValue::from_str(&text)))
        .transpose()
        .map_err(|_| "无法生成请求数据。".into())
}

pub async fn controlled(
    method: &str,
    path: &str,
    body: Option<&Value>,
    signal: Option<&AbortSignal>,
) -> Reply {
    let content = request_body(path, body)?;
    let response = fetch(
        method,
        path,
        content.as_ref(),
        "application/json",
        false,
        signal,
        None,
    )
    .await?;
    decode(response).await
}

pub async fn request_scoped(
    method: &str,
    path: &str,
    body: Option<&Value>,
    instance: &str,
) -> Reply {
    let content = request_body(path, body)?;
    let response = fetch(
        method,
        path,
        content.as_ref(),
        "application/json",
        false,
        None,
        Some(instance),
    )
    .await?;
    decode(response).await
}

pub async fn get(path: &str) -> Reply {
    request("GET", path, None).await
}

pub async fn post(path: &str, body: &Value) -> Result<Value, String> {
    request("POST", path, Some(body))
        .await
        .map_err(|err| reason(&err))
}

pub async fn upload(
    path: &str,
    file: &web_sys::File,
    signal: &AbortSignal,
    instance: &str,
) -> Reply {
    let response = fetch(
        "POST",
        path,
        Some(file),
        "application/octet-stream",
        false,
        Some(signal),
        Some(instance),
    )
    .await?;
    decode(response).await
}

pub async fn file_bytes(path: &str, instance: &str) -> Result<Vec<u8>, JsValue> {
    let Incoming { response, session } =
        fetch("GET", path, None, "", false, None, Some(instance)).await?;
    let data = JsFuture::from(response.array_buffer()?).await?;
    access::ensure_current(session)?;
    Ok(Uint8Array::new(&data).to_vec())
}

pub enum PreviewQuality {
    Complete,
    BundledFont,
    Incomplete,
}

pub async fn page_image(
    path: &str,
    instance: &str,
    signal: &AbortSignal,
) -> Result<(web_sys::Blob, PreviewQuality), JsValue> {
    let Incoming { response, session } =
        fetch("GET", path, None, "", false, Some(signal), Some(instance)).await?;
    let headers = response.headers();
    if headers.get("content-type")?.as_deref() != Some("image/png") {
        return Err(FORMAT.into());
    }
    let quality = match headers.get("x-pdf-preview")?.as_deref() {
        Some("ok") => PreviewQuality::Complete,
        Some("bundled-font") => PreviewQuality::BundledFont,
        Some("incomplete") => PreviewQuality::Incomplete,
        _ => return Err(FORMAT.into()),
    };
    let blob = JsFuture::from(response.blob()?)
        .await
        .map_err(|_| JsValue::from_str(CONNECTION))?
        .dyn_into::<web_sys::Blob>()?;
    access::ensure_current(session)?;
    if !(57.0..=9_437_184.0).contains(&blob.size()) {
        return Err(FORMAT.into());
    }
    Ok((blob, quality))
}

pub async fn for_instance(method: &str, path: &str, body: Option<&Value>, instance: &str) -> Reply {
    if !crate::workspace().is_some_and(|(_, id)| id == instance) {
        return Err(STALE.into());
    }
    let response = request(method, path, body).await?;
    if !crate::workspace().is_some_and(|(_, id)| id == instance) {
        return Err(STALE.into());
    }
    Ok(response)
}

pub async fn stream(
    path: &str,
    body: &Value,
    signal: &AbortSignal,
    mut event: impl FnMut(&str, &str),
) -> Reply {
    let content = JsValue::from_str(&body.to_string());
    let Incoming { response, session } = fetch(
        "POST",
        path,
        Some(&content),
        "application/json",
        true,
        Some(signal),
        None,
    )
    .await?;
    if !response
        .headers()
        .get("Content-Type")?
        .is_some_and(|v| v.split(';').next() == Some("application/x-ndjson"))
    {
        return Err(FORMAT.into());
    }
    let reader = response
        .body()
        .ok_or(FORMAT)?
        .get_reader()
        .dyn_into::<web_sys::ReadableStreamDefaultReader>()?;
    let mut frames = Frames::default();
    loop {
        let next = JsFuture::from(reader.read())
            .await
            .map_err(|_| JsValue::from_str(CONNECTION))?;
        if session != access::revision() {
            let _ = reader.cancel();
            return Err(access::LOCKED.into());
        }
        if signal.aborted() {
            return Err("已停止接收。".into());
        }
        if js_sys::Reflect::get(&next, &"done".into())?.is_truthy() {
            break;
        }
        let bytes = Uint8Array::new(&js_sys::Reflect::get(&next, &"value".into())?).to_vec();
        if let Err(reason) = frames.push(&bytes, &mut event) {
            let _ = reader.cancel();
            return Err(failure(frames.problem, &reason));
        }
    }
    frames.finish().map_err(Into::into)
}

/// Buffer raw bytes so split UTF-8 characters survive arbitrary network chunking.
#[derive(Default)]
struct Frames {
    pending: Vec<u8>,
    text: String,
    result: Option<Value>,
    problem: Option<Problem>,
}
impl Frames {
    fn push(&mut self, data: &[u8], event: &mut impl FnMut(&str, &str)) -> Result<(), String> {
        for chunk in data.split_inclusive(|&byte| byte == b'\n') {
            if self.pending.len() + chunk.len() > 4 * 1024 * 1024 {
                return Err(FORMAT.into());
            }
            self.pending.extend_from_slice(chunk);
            if !chunk.ends_with(b"\n") {
                continue;
            }
            if self.result.is_some() {
                return Err(FORMAT.into());
            }
            let frame: Value = serde_json::from_slice(&self.pending).map_err(|_| FORMAT)?;
            self.pending.clear();
            match frame["type"].as_str() {
                Some("phase") => event("phase", frame["phase"].as_str().ok_or(FORMAT)?),
                Some("delta") => {
                    let delta = frame["text"].as_str().ok_or(FORMAT)?;
                    if self.text.len() + delta.len() > 2 * 1024 * 1024 {
                        return Err(FORMAT.into());
                    }
                    self.text.push_str(delta);
                    event("delta", delta);
                }
                Some("done") if frame["result"]["status"] == "success" => {
                    self.result = Some(frame["result"].clone())
                }
                Some("error") => {
                    self.problem = Problem::parse(&frame);
                    return Err(frame["error"]["message"]
                        .as_str()
                        .filter(|s| s.len() <= 1536)
                        .unwrap_or("本次问答未完成。")
                        .to_owned());
                }
                _ => return Err(FORMAT.into()),
            }
        }
        Ok(())
    }
    fn finish(self) -> Result<Value, String> {
        if !self.pending.is_empty() || self.text.trim().is_empty() {
            return Err(FORMAT.into());
        }
        let mut result = self.result.ok_or(FORMAT)?;
        result["text"] = Value::String(self.text);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_numeric_requests_expand_large_floats_that_would_fail_on_reload() {
        let body =
            serde_json::json!({"values":[1_000_000_000_000_000_128_f64, null, -2_f64.powi(64)]});
        for path in [
            "/api/v1/analysis",
            "/api/v1/figure",
            "/api/v1/workspaces/one/tools/rust/figure.workflow/run",
            "/api/v1/workspaces/one/tools/rust/data.descriptive/prepare",
        ] {
            let encoded = encode_body(path, &body).unwrap();
            assert_eq!(
                crate::statistics::numeric_json::parse(&encoded).unwrap(),
                body
            );
        }
        for path in [
            "/api/v1/settings",
            "/api/v1/workspaces/one/tools/rust/standard.citation.ama/run",
            "/api/v1/workspaces/one/external-tools/python/chart/prepare",
            "/api/v1/workspaces/one/tools/rust/figure.workflow/state",
        ] {
            assert_eq!(encode_body(path, &body).unwrap(), body.to_string());
        }
    }

    #[test]
    fn only_local_api_routes_are_accepted() {
        for url in [
            "https://example.com/api/v1/",
            "//x",
            "/api/v1/../asset",
            "/api/v1/x#y",
            "/api/v1/x\n",
        ] {
            assert!(check_path(url).is_err());
        }
        assert!(check_path("/api/v1/workspaces/test/papers?q=1").is_ok());
    }
    #[test]
    fn terminal_errors_never_turn_into_text_or_trigger_recovery_by_message() {
        for (code, problem) in [
            ("context_expired", Some(Problem::ContextExpired)),
            ("model_changed", Some(Problem::ModelChanged)),
            ("busy", Some(Problem::Busy)),
            ("note_changed", Some(Problem::NoteConflict)),
            ("note_not_found", Some(Problem::NoteConflict)),
            ("paper_changed", Some(Problem::ExcerptConflict)),
            ("paper_not_found", Some(Problem::ExcerptConflict)),
            ("page_not_found", Some(Problem::ExcerptConflict)),
            ("invalid_selection", Some(Problem::ExcerptConflict)),
            ("workspace_changed", None),
            ("invalid_input", None),
        ] {
            let frame = serde_json::json!({"type":"error","error":{"message":"context_expired","code":code}});
            let mut frames = Frames::default();
            assert!(
                frames
                    .push(format!("{frame}\n").as_bytes(), &mut |_, _| panic!(
                        "unexpected display event"
                    ))
                    .is_err()
            );
            assert_eq!(frames.problem, problem);
            assert!(frames.text.is_empty());
        }
    }
    #[test]
    fn ndjson_reassembles_split_utf8_and_requires_one_complete_reply() {
        let data = "{\"type\":\"phase\",\"phase\":\"generating\"}\n{\"type\":\"delta\",\"text\":\"模型🧭\"}\n{\"type\":\"done\",\"result\":{\"status\":\"success\"}}\n";
        let mut events = Vec::new();
        let mut frames = Frames::default();
        for b in data.as_bytes() {
            frames
                .push(&[*b], &mut |k, s| events.push((k.to_owned(), s.to_owned())))
                .unwrap();
        }
        assert_eq!(frames.finish().unwrap()["text"], "模型🧭");
        assert_eq!(events[0].1, "generating");
        assert_eq!(events[1].1, "模型🧭");
        for bad in [
            data.trim_end().to_owned(),
            data.repeat(2),
            data.lines().take(2).collect::<Vec<_>>().join("\n"),
            "{}\n".into(),
        ] {
            let mut frames = Frames::default();
            let result = frames
                .push(bad.as_bytes(), &mut |_, _| {})
                .and_then(|_| frames.finish());
            assert!(result.is_err());
        }
    }
}
