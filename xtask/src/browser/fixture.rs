//! Deterministic local model and test papers. Never contact an external host.
use super::{LOCAL, POLL, Process};
use crate::Result;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub(super) const SUMMARY: &str = "这份样本报告发布于五月。";
const ENDPOINT: &str = "/proxy/v1/chat/completions";
const OLLAMA: &str = "/proxy/api/chat";
const TAGS: &str = "/proxy/api/tags";

#[derive(Default)]
struct Calls {
    // (summary request, includes previous summary)
    log: Vec<(bool, bool)>,
    inventories: usize,
    error: Option<String>,
}

pub(super) struct Model {
    port: u16,
    state: Arc<Mutex<Calls>>,
    stop: Arc<AtomicBool>,
    resume: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Model {
    pub(super) fn start() -> Result<Self> {
        let listener = TcpListener::bind((LOCAL, 0))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let state = Arc::new(Mutex::new(Calls::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (resume, gate) = mpsc::channel();
        let (calls, done) = (Arc::clone(&state), Arc::clone(&stop));
        let worker = thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                let result = match listener.accept() {
                    Ok((stream, _)) => reply(stream, &calls, &gate),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(POLL);
                        continue;
                    }
                    Err(e) => Err(e.into()),
                };
                if let Err(e) = result {
                    calls.lock().expect("model state").error = Some(e.to_string());
                    return;
                }
            }
        });
        Ok(Self {
            port,
            state,
            stop,
            resume,
            worker: Some(worker),
        })
    }
    pub(super) fn url(&self) -> String {
        format!("http://{LOCAL}:{}{ENDPOINT}", self.port)
    }
    pub(super) fn ollama(&self) -> String {
        format!("http://{LOCAL}:{}{OLLAMA}", self.port)
    }
    pub(super) fn finish_native_answer(&self) -> Result<()> {
        self.resume
            .send(())
            .map_err(|_| "Native model exited early".into())
    }
    pub(super) fn inventories(&self, expected: usize) -> Result<()> {
        let observed = self
            .state
            .lock()
            .map_err(|_| "model worker failed")?
            .inventories;
        if observed != expected {
            return Err(format!(
                "Expected {expected} explicit inventory reads, observed {observed}"
            )
            .into());
        }
        Ok(())
    }
    pub(super) fn check_idle(&self) -> Result<()> {
        self.check_requests(false)?;
        if !self
            .state
            .lock()
            .map_err(|_| "model worker failed")?
            .log
            .is_empty()
        {
            return Err("A non-chat scenario contacted the model".into());
        }
        Ok(())
    }
    pub(super) fn verify(&self) -> Result<()> {
        self.check_requests(true)
    }
    pub(super) fn check_requests(&self, complete: bool) -> Result<()> {
        let state = self.state.lock().map_err(|_| "model worker failed")?;
        if let Some(e) = &state.error {
            return Err(e.clone().into());
        }
        let expected = [
            (false, false),
            (true, false),
            (false, true),
            (false, false),
            (true, false),
            (false, false), // Rewrite of the first workspace question.
            (false, true),  // Explicit continuation of the original second answer.
            (false, false), // The next conversation is independent.
            (false, true),  // Deleting it leaves the original cursor intact.
            (false, false), // Native Ollama starts without a cursor.
            (false, false), // Regenerate a root question with an expired draft.
            (false, false), // Regenerate again after selecting a valid parent.
            (false, false), // Continue the selected answer, which has no summary.
        ];
        if (complete && state.log != expected) || !expected.starts_with(&state.log) {
            return Err(format!("Unexpected model calls or context leak: {:?}", state.log).into());
        }
        Ok(())
    }
}
impl Drop for Model {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.resume.send(());
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

enum Request {
    Inventory,
    Chat { native: bool, body: Value },
}

fn read_request(stream: &mut TcpStream) -> Result<Request> {
    let mut buffer = Vec::new();
    let mut chunk = [0; 8192];
    let (start, len, native) = loop {
        if buffer.len() >= 32_768 {
            return Err("Model request headers too large".into());
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Err("Model request closed early".into());
        }
        buffer.extend_from_slice(&chunk[..n]);
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut req = httparse::Request::new(&mut headers);
        if let httparse::Status::Complete(offset) = req.parse(&buffer)? {
            if req.headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("Authorization")
                    || h.name.eq_ignore_ascii_case("x-api-key")
                    || h.name.eq_ignore_ascii_case("Cookie")
            }) {
                return Err("Unexpected credential sent to model fixture".into());
            }
            if req.method == Some("GET") && req.path == Some(TAGS) {
                if buffer.len() != offset
                    || req.headers.iter().any(|h| {
                        h.name.eq_ignore_ascii_case("transfer-encoding")
                            || (h.name.eq_ignore_ascii_case("content-length") && h.value != b"0")
                    })
                {
                    return Err("Inventory request included a body".into());
                }
                return Ok(Request::Inventory);
            }
            if req.method != Some("POST") || !matches!(req.path, Some(ENDPOINT | OLLAMA)) {
                return Err("Unexpected model route or method".into());
            }
            let header = req
                .headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("Content-Length"))
                .ok_or("Missing model request length")?;
            let len = std::str::from_utf8(header.value)?.parse::<usize>()?;
            if len > 2 * 1024 * 1024 {
                return Err("Model request too large".into());
            }
            break (offset, len, req.path == Some(OLLAMA));
        }
    };
    if let Some(missing) = (start + len).checked_sub(buffer.len()) {
        stream.take(missing as u64).read_to_end(&mut buffer)?;
    }
    if buffer.len() != start + len {
        return Err("Model request has the wrong length".into());
    }
    Ok(Request::Chat {
        native,
        body: serde_json::from_slice(&buffer[start..])?,
    })
}

fn reply(mut stream: TcpStream, state: &Mutex<Calls>, gate: &mpsc::Receiver<()>) -> Result<()> {
    // Windows can inherit the listener's nonblocking mode. Read a complete
    // request with timeouts even when the client's body arrives later.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let Request::Chat {
        native,
        body: request,
    } = read_request(&mut stream)?
    else {
        state.lock().map_err(|_| "model worker failed")?.inventories += 1;
        let data = serde_json::to_vec(&json!({"models":[
            {"name":"sample:local", "size":1610612736, "digest":"private-fixture"},
            {"name":"sample:local"}, {"name":"alpha:small"},
            {"name":"sample:cloud"},{"name":"bridge","remote_host":"private-fixture"}
        ]}))?;
        return respond(&mut stream, "application/json", &data);
    };
    if native != (request["model"] == "sample:local") || (native && request["stream"] != true) {
        return Err("Model format did not match its configured endpoint".into());
    }
    let messages = &request["messages"];
    let system = messages[0]["content"]
        .as_str()
        .ok_or("Missing model instructions")?;
    let input = messages[1]["content"]
        .as_str()
        .ok_or("Missing model input")?;
    let summary = system.contains("Summarize the earlier conversation");
    let index = {
        let mut state = state.lock().map_err(|_| "model worker failed")?;
        state.log.push((summary, input.contains(SUMMARY)));
        state.log.len()
    };
    if !summary && !input.to_ascii_lowercase().contains("quartzprobe") {
        return Err("Model did not receive the synthetic paper".into());
    }
    let answer = if summary {
        SUMMARY.to_owned()
    } else if index == 1 {
        format!(
            "## 核对日期\n\n五月 [1]\n\n{}",
            "报告日期复核。".repeat(180)
        )
    } else if index == 3 {
        concat!(
            "## 分析过程\n资料提到五月 [1]。\n## 结论\n已找到日期 [1]。\n\n",
            "示例 $x^2$，另有一式\n\n$$\\frac{a}{b}$$\n\n",
            "保留原文 $\\unknown{x}$ 和行内代码 `$x^3$`。\n",
            "## 局限性\n时间精度仅到月份。"
        )
        .into()
    } else {
        "## 分析过程\n资料提到五月 [1]。\n## 结论\n已找到日期 [1]。\n## 局限性\n时间精度仅到月份。"
            .into()
    };
    let (mime, data) = if native {
        let mut lines = Vec::new();
        for part in [
            json!({"model":"sample:local","message":{"role":"assistant","thinking":"private-fixture","content":"原生服务。"},"done":false}),
            json!({"model":"sample:local","message":{"role":"assistant","content":answer},"done":false}),
            json!({"model":"sample:local","done":true,"done_reason":"stop","prompt_eval_count":79,"eval_count":23}),
        ] {
            serde_json::to_writer(&mut lines, &part)?;
            lines.push(b'\n');
        }
        ("application/x-ndjson", lines)
    } else {
        (
            "application/json",
            serde_json::to_vec(
                &json!({"choices":[{"finish_reason":"stop","message":{"content":answer}}],
            "usage":{"prompt_tokens":160,"completion_tokens":48}}),
            )?,
        )
    };
    if native {
        // Hold the HTTP body open until the browser has seen progress but
        // neither the draft answer nor private reasoning from the first line.
        let end = data
            .iter()
            .position(|&byte| byte == b'\n')
            .ok_or("Missing first native frame")?
            + 1;
        response_headers(&mut stream, mime, data.len())?;
        stream.write_all(&data[..end])?;
        gate.recv_timeout(super::WAIT)?;
        stream.write_all(&data[end..])?;
        return Ok(());
    }
    respond(&mut stream, mime, &data)
}

fn respond(stream: &mut TcpStream, mime: &str, data: &[u8]) -> Result<()> {
    response_headers(stream, mime, data.len())?;
    stream.write_all(data)?;
    Ok(())
}

fn response_headers(stream: &mut TcpStream, mime: &str, len: usize) -> Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
    )?;
    Ok(())
}

pub(super) fn shutdown(port: u16, server: &mut Process) {
    if let Ok(mut stream) = TcpStream::connect((LOCAL, port)) {
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = write!(
            stream,
            "POST /api/v1/shutdown HTTP/1.1\r\nHost: {LOCAL}:{port}\r\nX-SuperMedicine: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until && matches!(server.0.try_wait(), Ok(None)) {
            thread::sleep(POLL);
        }
    }
}

// A real three-page PDF, including a blank physical second page. The full-text
// query occurs once on page one and twice with different casing on page three.
pub(super) fn pdf() -> Vec<u8> {
    let mut pdf = "%PDF-1.4\n".to_owned();
    let mut positions = Vec::new();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 3 /Kids [4 0 R 6 0 R 8 0 R] >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
    ];
    for (n, text) in [
        (5, "First: qProbe"),
        (7, ""),
        (9, "Third: Qprobe and qprobe."),
    ] {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << /Font << /F1 3 0 R >> /XObject << /Scan 10 0 R >> >> /Contents {n} 0 R >>"));
        let stream = if text.is_empty() {
            "q 600 0 0 800 0 0 cm /Scan Do Q\n".to_owned()
        } else {
            format!("BT /F1 12 Tf 40 700 Td ({text}) Tj ET\n")
        };
        objects.push(format!(
            "<< /Length {} >>\nstream\n{stream}endstream",
            stream.len()
        ));
    }
    // A one-pixel RGB scan, including its exact byte length. Page two has
    // visible content but contributes no text to search, quotes or chat.
    objects.push("<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceRGB /Length 3 >>\nstream\n0zz\nendstream".into());
    for (idx, object) in objects.iter().enumerate() {
        positions.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", idx + 1));
    }
    let xref = pdf.len();
    pdf.push_str("xref\n0 11\n0000000000 65535 f \n");
    for offset in positions {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Root 1 0 R /Size 11 >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    pdf.into_bytes()
}
