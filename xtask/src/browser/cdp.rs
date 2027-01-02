//! A synchronous DevTools client for our disposable Chrome target only.
//! Rust drives the test. Runtime expressions inspect the DOM, drive forms and
//! load a local image to check interception. Streams use real network responses.
use super::{LOCAL, POLL, Process, WAIT, isolated};
use crate::Result;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    net::TcpStream,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket, client};

// A navigation refresh and a form submission can use the same URL. Only the
// response to the selected method and CDP request ID can satisfy this check.
struct ExpectedError {
    method: &'static str,
    path: String,
    status: u16,
    network_id: Option<String>,
}

struct NoteSave {
    url: String,
    network_id: Option<String>,
}

enum FetchProbe {
    Loading(String),
    Paused(String),
}

impl NoteSave {
    fn observe(&mut self, params: &Value) -> Result<()> {
        if params["request"]["method"] != "POST" || params["request"]["url"] != self.url {
            return Err("Unexpected request during note save".into());
        }
        let id = params["networkId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Missing note network ID")?;
        match &self.network_id {
            None if params.get("responseStatusCode").is_none()
                && params.get("responseErrorReason").is_none() =>
            {
                self.network_id = Some(id.to_owned());
                Ok(())
            }
            Some(first) if id == first && params["responseStatusCode"] == 200 => Ok(()),
            _ => Err("Expected the successful response to the same note submission".into()),
        }
    }
}

pub(super) struct Page {
    chrome: Process,
    socket: WebSocket<TcpStream>,
    session: String,
    serial: u64,
    ready_documents: BTreeSet<String>,
    requests: BTreeSet<String>,
    finished: Vec<String>,
    expect_chat_error: bool,
    expect_provider_conflict: bool,
    expected_error: Option<ExpectedError>,
    workspace_creates: usize,
    pub(super) chat_requests: usize,
    pub(super) source_lookups: usize,
    pub(super) paper_reads: usize,
    origin: String,
    cancel_reload: Option<bool>,
    held_request: Option<String>,
    expected_get: Option<String>,
    fetch_probe: Option<FetchProbe>,
    note_save: Option<NoteSave>,
    reject_preflight: Option<String>,
    pub(super) figure_requests: usize,
    pub(super) external_preflights: usize,
    pub(super) native_runs: usize,
    pub(super) template_writes: usize,
    held_upload: bool,
}

impl Page {
    pub(super) fn launch(exe: &Path, dir: &Path, downloads: &Path, origin: &str) -> Result<Self> {
        Self::start(exe, dir, downloads, origin, None)
    }

    pub(super) fn launch_https(
        exe: &Path,
        dir: &Path,
        downloads: &Path,
        origin: &str,
        spki: [u8; 32],
    ) -> Result<Self> {
        if !origin.starts_with("https://127.0.0.1:") {
            return Err("Test certificate must be bound to loopback".into());
        }
        Self::start(exe, dir, downloads, origin, Some(spki))
    }

    fn start(
        exe: &Path,
        dir: &Path,
        downloads: &Path,
        origin: &str,
        spki: Option<[u8; 32]>,
    ) -> Result<Self> {
        let profile = dir.join("profile");
        fs::create_dir(&profile)?;
        let mut cmd = isolated(exe, dir);
        // Chrome validates that the chosen user-data-dir differs from the
        // platform default before it enables a DevTools endpoint on Windows.
        #[cfg(windows)]
        for key in [
            "APPDATA",
            "LOCALAPPDATA",
            "USERPROFILE",
            "PROGRAMFILES",
            "PROGRAMFILES(X86)",
            "ProgramW6432",
            "SystemDrive",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        if let Some(hash) = spki {
            // Trust just the fresh fixture key in this disposable profile.
            cmd.arg(format!(
                "--ignore-certificate-errors-spki-list={}",
                STANDARD.encode(hash)
            ));
        }
        cmd.args([
            "--headless=new",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-extensions",
            "--disable-sync",
            "--disable-default-apps",
            "--no-proxy-server",
            "--disable-popup-blocking",
            "--disable-dev-shm-usage",
            "--window-size=1360,940",
            "--remote-debugging-port=0",
            "--remote-debugging-address=127.0.0.1",
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("about:blank");
        let mut chrome = Process::start(cmd, dir, "chrome.log")?;
        let (port, path) = chrome.wait_for("headless Chrome", || {
            let data = fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
            let mut lines = data.lines();
            let port = lines.next()?.parse::<u16>().ok()?;
            let path = lines.next()?.strip_prefix("/devtools/browser/")?;
            if path.is_empty() || !path.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
                return None;
            }
            Some((port, path.to_owned()))
        })?;
        let transport = TcpStream::connect((LOCAL, port))?;
        transport.set_read_timeout(Some(WAIT))?;
        transport.set_write_timeout(Some(WAIT))?;
        transport.set_nodelay(true)?;
        let (socket, _) = client(
            format!("ws://{LOCAL}:{port}/devtools/browser/{path}"),
            transport,
        )?;
        let mut page = Self {
            chrome,
            socket,
            session: String::new(),
            serial: 0,
            ready_documents: BTreeSet::new(),
            requests: BTreeSet::new(),
            finished: Vec::new(),
            expect_chat_error: false,
            expect_provider_conflict: false,
            expected_error: None,
            workspace_creates: 0,
            chat_requests: 0,
            source_lookups: 0,
            paper_reads: 0,
            origin: origin.to_owned(),
            cancel_reload: None,
            held_request: None,
            expected_get: None,
            fetch_probe: None,
            note_save: None,
            reject_preflight: None,
            figure_requests: 0,
            external_preflights: 0,
            native_runs: 0,
            template_writes: 0,
            held_upload: false,
        };
        page.call(
            "Browser.setDownloadBehavior",
            json!({"behavior":"allow","downloadPath":downloads}),
        )?;
        let target = page.call("Target.createTarget", json!({"url":"about:blank"}))?;
        let session = page.call(
            "Target.attachToTarget",
            json!({"targetId":target["targetId"],"flatten":true}),
        )?;
        page.session = session["sessionId"]
            .as_str()
            .ok_or("Chrome did not attach to the test tab")?
            .to_owned();
        for method in ["Page.enable", "Runtime.enable", "Network.enable"] {
            page.call(method, json!({}))?;
        }
        page.call("Page.setLifecycleEventsEnabled", json!({"enabled":true}))?;
        page.navigate_local(&format!("{origin}/"))?;
        Ok(page)
    }

    pub(super) fn navigate_local(&mut self, url: &str) -> Result<()> {
        if !url.starts_with(&format!("{}/", self.origin)) {
            return Err("Refusing a non-fixture navigation".into());
        }
        self.expect_navigation(|page| {
            let navigation = page.call("Page.navigate", json!({"url":url}))?;
            if let Some(error) = navigation["errorText"].as_str() {
                return Err(format!("Cannot navigate to local test server: {error}").into());
            }
            Ok(())
        })
    }

    fn main_document(&mut self) -> Result<String> {
        self.call("Page.getFrameTree", json!({}))?["frameTree"]["frame"]["loaderId"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "Missing main document loader".into())
    }

    // A navigation command can return while the old JS context is being
    // destroyed. Observe the new top-level document without evaluating
    // scripts in either context or replaying the action that started it.
    pub(super) fn expect_navigation(
        &mut self,
        action: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let previous = self.main_document()?;
        action(self)?;
        let end = Instant::now() + WAIT;
        loop {
            let current = self.main_document()?;
            if current != previous && self.ready_documents.contains(&current) {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err("Timed out waiting for the new main document".into());
            }
            thread::sleep(POLL);
        }
    }

    fn expect_error(&mut self, method: &'static str, path: &str, status: u16) {
        assert!(self.expected_error.is_none(), "Unobserved API error");
        self.expected_error = Some(ExpectedError {
            method,
            path: path.to_owned(),
            status,
            network_id: None,
        });
    }

    pub(super) fn expect_access_denied(&mut self) {
        self.expect_error("GET", "/api/v1/access", 401);
    }

    pub(super) fn save_removed_note(&mut self, workspace: &str, id: &str) -> Result<()> {
        let path = format!("/api/v1/workspaces/{workspace}/experiences/{id}");
        self.expect_error("PATCH", &path, 404);
        self.click("#btn-save-experience")?;
        self.text(".app-dialog", "原笔记已修改或删除")?;
        if self.expected_error.is_some() {
            return Err("Missing revision-bound update of the removed note".into());
        }
        Ok(())
    }

    pub(super) fn save_removed_excerpt(&mut self, workspace: &str) -> Result<()> {
        let path = format!("/api/v1/workspaces/{workspace}/experiences");
        self.expect_error("POST", &path, 404);
        self.click("#btn-save-experience")?;
        self.text(".app-dialog", "原文已变化")?;
        if self.expected_error.is_some() {
            return Err("Missing private note rejection after paper removal".into());
        }
        Ok(())
    }

    /// Drop authorization on a single fixture write. The real server must
    /// reject it, and signing in again must not replay the form submission.
    pub(super) fn expire_workspace_create(&mut self) -> Result<()> {
        let path = "/api/v1/workspaces";
        self.expect_error("POST", path, 401);
        self.enable_fetch(&format!("{}{path}", self.origin), "Request")?;
        self.click("#btn-save-workspace")?;
        self.wait_for_intercept("Missing protected workspace creation")?;
        let id = self
            .held_request
            .take()
            .ok_or("Expected a paused workspace creation")?;
        self.call(
            "Fetch.continueRequest",
            json!({"requestId":id, "headers":[
                {"name":"X-SuperMedicine","value":"1"},
                {"name":"Content-Type","value":"application/json"}
            ]}),
        )?;
        self.call("Fetch.disable", json!({}))?;
        self.text("#access-status", "不会自动重试")?;
        self.check_workspace_creates(1)
    }

    pub(super) fn check_workspace_creates(&self, expected: usize) -> Result<()> {
        if self.expected_error.is_some() || self.workspace_creates != expected {
            return Err("Unexpected authentication result or repeated workspace submission".into());
        }
        Ok(())
    }

    /// Pause the composer's model lookup. A second request loses its credentials
    /// while the first is still unresolved, as on a slow connection.
    pub(super) fn expire_busy_chat(&mut self) -> Result<()> {
        let path = "/api/v1/status";
        self.enable_fetch(&format!("{}{path}", self.origin), "Request")?;
        self.click("#send-btn")?;
        self.wait_for_intercept("Missing model lookup")?;
        let _pending = self.held_request.take().ok_or("Expected a paused lookup")?;
        self.until("#chat-input", "e?.readOnly")?;
        self.expect_error("GET", path, 401);
        self.click("#status-bar")?;
        self.click("#web-auth-save")?;
        self.wait_for_intercept("Missing status refresh")?;
        let id = self
            .held_request
            .take()
            .ok_or("Expected a paused refresh")?;
        self.call(
            "Fetch.continueRequest",
            json!({"requestId":id,"headers":[{"name":"X-SuperMedicine","value":"1"}]}),
        )?;
        self.text("#access-status", "不会自动重试")?;
        // The old lookup must no longer own the editor, even before the
        // browser is allowed to release any remaining intercepted requests.
        self.until("#chat-input", "e && !e.readOnly")?;
        self.call("Fetch.disable", json!({}))?;
        Ok(())
    }

    // Chrome can acknowledge Fetch.enable before the renderer starts pausing
    // requests. Prove readiness with a detached image in this same tab. Only
    // the read-only probe can repeat, never the action under test.
    fn enable_fetch(&mut self, url: &str, stage: &str) -> Result<()> {
        let prefix = format!("{}/favicon.ico?sm-fetch-{}-", self.origin, self.serial);
        self.call("Fetch.enable", json!({"patterns":[
            {"urlPattern":url, "requestStage":stage},
            {"urlPattern":format!("{prefix}*"), "resourceType":"Image", "requestStage":"Request"}
        ]}))?;
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            match &self.fetch_probe {
                None => {
                    let url = format!("{prefix}{}", self.serial);
                    self.fetch_probe = Some(FetchProbe::Loading(url.clone()));
                    self.eval(&format!("void (new Image().src = {})", json!(url)))?;
                }
                Some(FetchProbe::Loading(_)) => {
                    self.eval("document.readyState")?;
                    if matches!(self.fetch_probe, Some(FetchProbe::Loading(_))) {
                        thread::sleep(POLL);
                    }
                }
                Some(FetchProbe::Paused(id)) => {
                    self.call("Fetch.continueRequest", json!({"requestId":id}))?;
                    self.fetch_probe = None;
                    return Ok(());
                }
            }
        }
        Err("Chrome did not arm request interception in the fixture tab".into())
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.serial += 1;
        let mut cmd = json!({"id":self.serial,"method":method,"params":params});
        if !self.session.is_empty() && !method.starts_with("Browser.") {
            cmd["sessionId"] = json!(self.session);
        }
        self.socket.send(Message::Text(cmd.to_string().into()))?;
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            let msg = self.socket.read()?;
            if msg.is_close() {
                return Err("Chrome closed the test connection".into());
            }
            if !msg.is_text() {
                continue;
            }
            let event: Value = serde_json::from_str(msg.to_text()?)?;
            if event["id"] == self.serial {
                if let Some(error) = event.get("error") {
                    return Err(format!("Chrome {method}: {error}").into());
                }
                return Ok(event["result"].clone());
            }
            self.observe(&event)?;
        }
        Err(format!("Chrome timed out on {method}").into())
    }

    fn observe(&mut self, event: &Value) -> Result<()> {
        // A modal can open while the outer Page.reload call is awaiting
        // its own reply. Send the dismissal without re-entering call().
        const DISMISS: u64 = 2_000_000_000;
        if event["id"] == DISMISS {
            if event.get("error").is_some() {
                return Err("Could not dismiss reload prompt".into());
            }
            self.cancel_reload = Some(true);
            return Ok(());
        }
        let params = &event["params"];
        let request = params["requestId"].as_str().unwrap_or_default();
        if let Some(FetchProbe::Loading(url)) = &self.fetch_probe
            && event["sessionId"] == self.session
        {
            match event["method"].as_str() {
                Some("Fetch.requestPaused") if params["request"]["url"] == *url => {
                    if params["request"]["method"] != "GET"
                        || params["resourceType"] != "Image"
                        || params.get("responseStatusCode").is_some()
                        || params.get("responseErrorReason").is_some()
                        || request.is_empty()
                    {
                        return Err("Unexpected request interception probe".into());
                    }
                    self.fetch_probe = Some(FetchProbe::Paused(request.to_owned()));
                    return Ok(());
                }
                Some("Network.responseReceived") if params["response"]["url"] == *url => {
                    // This GET completed without pausing. Try a new URL.
                    self.fetch_probe = None;
                    return Ok(());
                }
                _ => {}
            }
        }
        match event["method"].as_str().unwrap_or_default() {
            "Page.lifecycleEvent"
                if event["sessionId"] == self.session && params["name"] == "DOMContentLoaded" =>
            {
                if let Some(id) = params["loaderId"].as_str().filter(|id| !id.is_empty()) {
                    self.ready_documents.insert(id.to_owned());
                }
            }
            "Page.javascriptDialogOpening" => {
                if params["type"] != "beforeunload" || self.cancel_reload != Some(false) {
                    return Err("Unexpected native browser prompt".into());
                }
                let reply = json!({"id":DISMISS,"method":"Page.handleJavaScriptDialog",
                    "params":{"accept":false},"sessionId":self.session});
                self.socket.send(Message::Text(reply.to_string().into()))?;
            }
            "Fetch.requestPaused" => {
                if let Some(save) = &mut self.note_save {
                    if self.held_request.is_some() || request.is_empty() {
                        return Err("Duplicate or unidentified note interception".into());
                    }
                    save.observe(params)?;
                    self.held_request = Some(request.to_owned());
                    return Ok(());
                }
                if let Some(url) = self.expected_get.take() {
                    if params["request"]["method"] != "GET"
                        || params["request"]["url"] != url
                        || params["responseStatusCode"] != 200
                        || request.is_empty()
                        || self.held_request.is_some()
                    {
                        return Err("Unexpected intercepted list or note source response".into());
                    }
                    self.held_request = Some(request.to_owned());
                    return Ok(());
                }
                if params["request"]["url"]
                    .as_str()
                    .is_some_and(|url| url.contains("/papers/upload?"))
                    && params["request"]["method"] == "POST"
                    && params.get("responseStatusCode").is_none()
                    && !request.is_empty()
                    && !self.held_upload
                {
                    self.held_upload = true;
                    return Ok(());
                }
                let request_stage = params.get("responseStatusCode").is_none()
                    && (self
                        .reject_preflight
                        .as_ref()
                        .is_some_and(|url| params["request"]["url"] == url.as_str())
                        || self.expected_error.as_ref().is_some_and(|expected| {
                            expected.status == 401
                                && params["request"]["method"] == expected.method
                                && params["request"]["url"]
                                    == format!("{}{}", self.origin, expected.path)
                        }));
                let paper = params["request"]["method"] == "GET"
                    && params["request"]["url"].as_str().is_some_and(|url| {
                        url.starts_with(&format!("{}/api/v1/workspaces/demo/papers/", self.origin))
                    });
                let chat_status = self.origin.starts_with("https://127.0.0.1:")
                    && params.get("responseStatusCode").is_none()
                    && params["request"]["method"] == "GET"
                    && params["request"]["url"] == format!("{}/api/v1/status", self.origin);
                if self.held_request.is_some()
                    || request.is_empty()
                    || (!chat_status && !paper && params["request"]["method"] != "POST")
                    || (!chat_status && !request_stage && params["responseStatusCode"] != 200)
                {
                    return Err("Unexpected intercepted request".into());
                }
                self.held_request = Some(request.to_owned());
            }
            "Runtime.exceptionThrown" => {
                let detail = &params["exceptionDetails"];
                return Err(format!(
                    "Uncaught page exception: {}",
                    detail["exception"]["description"]
                        .as_str()
                        .or_else(|| detail["text"].as_str())
                        .unwrap_or("unknown")
                )
                .into());
            }
            "Inspector.targetCrashed" => return Err("Chrome test renderer crashed".into()),
            "Network.requestWillBeSent" => {
                let url = params["request"]["url"].as_str().unwrap_or_default();
                if let Some(expected) = &mut self.expected_error
                    && params["request"]["method"] == expected.method
                    && url.strip_prefix(&self.origin) == Some(expected.path.as_str())
                {
                    if request.is_empty() || expected.network_id.is_some() {
                        return Err("Expected one request for the selected API error".into());
                    }
                    expected.network_id = Some(request.to_owned());
                }
                if url.contains("/chat-archives") {
                    if url.contains('?') {
                        return Err("Archive search leaked data into the URL".into());
                    }
                    if url.ends_with("/chat-archives") && params["request"]["method"] == "POST" {
                        let post = params["request"]["postData"]
                            .as_str()
                            .ok_or("Missing archive body")?;
                        if [
                            "保留的草稿",
                            "论文草稿",
                            "Verified report issued",
                            super::fixture::SUMMARY,
                            "private-fixture",
                            "\"cursor\"",
                            "\"quote\"",
                            "\"text\"",
                            "\"paper_id\"",
                        ]
                        .iter()
                        .any(|value| post.contains(value))
                        {
                            return Err("Archive request included private or transient data".into());
                        }
                    }
                }
                let path = url.split('?').next().unwrap_or_default();
                if params["request"]["method"] == "GET"
                    && let Some(route) = path.strip_prefix(&self.origin)
                    && let Some(route) = route.strip_prefix("/api/v1/workspaces/")
                    && let Some((_, route)) = route.split_once('/')
                {
                    if route.starts_with("experiences/") && route.ends_with("/source") {
                        self.source_lookups += 1;
                    }
                    if let Some(paper) = route.strip_prefix("papers/")
                        && (!paper.contains('/') || paper.contains("/pages/"))
                    {
                        self.paper_reads += 1;
                    }
                }
                if params["request"]["method"] == "POST"
                    && (path.ends_with("/api/v1/chat")
                        || path.ends_with("/ask")
                        || path.contains("/chat/context"))
                {
                    self.chat_requests += 1;
                }
                if path.ends_with("/api/v1/workspaces") && params["request"]["method"] == "POST" {
                    self.workspace_creates += 1;
                }
                if path.ends_with("/api/v1/self-evolution/generate")
                    && params["request"]["method"] == "POST"
                {
                    self.template_writes += 1;
                }
                if path.contains("/tools/rust/") && path.ends_with("/run") {
                    self.native_runs += 1;
                }
                if path.strip_prefix(&self.origin) == Some("/api/v1/figure")
                    && params["request"]["method"] == "POST"
                {
                    self.figure_requests += 1;
                }
                if (path.ends_with("/external-tools") || path.contains("/external-tools/"))
                    && params["request"]["method"] != "GET"
                {
                    if !path.ends_with("/prepare") || params["request"]["method"] != "POST" {
                        return Err(
                            "The browser attempted to manage or execute an external tool".into(),
                        );
                    }
                    self.external_preflights += 1;
                }
                if (url.starts_with("http:") || url.starts_with("https:"))
                    && !url.starts_with(&format!("{}/", self.origin))
                {
                    return Err("Test page tried to access a non-fixture origin".into());
                }
            }
            "Network.responseReceived" => {
                let response = &params["response"];
                let url = response["url"].as_str().unwrap_or_default();
                if let Some(path) = url.strip_prefix(&self.origin)
                    && path.starts_with("/api/")
                {
                    if let Some(expected) = self.expected_error.take_if(|expected| {
                        expected.path == path && expected.network_id.as_deref() == Some(request)
                    }) {
                        if response["status"].as_f64() != Some(f64::from(expected.status)) {
                            return Err(format!(
                                "Expected HTTP {} for {path}, received {}",
                                expected.status, response["status"]
                            )
                            .into());
                        }
                        return Ok(());
                    }
                    if self.reject_preflight.as_deref() == Some(url) {
                        self.reject_preflight = None;
                        if response["status"].as_f64() != Some(422.) {
                            return Err("The server accepted a stale external preflight".into());
                        }
                        return Ok(());
                    }
                    if self.expect_provider_conflict
                        && path.starts_with("/api/v1/llm/providers?expected_revision=")
                        && response["status"].as_f64() == Some(409.)
                    {
                        self.expect_provider_conflict = false;
                        return Ok(());
                    }
                    if response["status"].as_f64().unwrap_or(500.) >= 400. {
                        return Err(format!(
                            "Fixture API {} returned {}",
                            path.split('?').next().unwrap_or(""),
                            response["status"]
                        )
                        .into());
                    }
                    if response["mimeType"] == "application/x-ndjson" {
                        // The client cancels its reader after a terminal error frame.
                        // Only the deliberately rejected request is checked in the UI.
                        if self.expect_chat_error && path == "/api/v1/chat" {
                            self.expect_chat_error = false;
                        } else {
                            self.requests.insert(request.to_owned());
                        }
                    }
                }
            }
            "Network.loadingFinished" if self.requests.remove(request) => {
                self.finished.push(request.to_owned())
            }
            "Network.loadingFailed" if self.requests.remove(request) => {
                return Err("Chat stream was interrupted".into());
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn reject_chat(&mut self, draft: &str, reason: &str) -> Result<()> {
        self.rejected_message(draft, "#chat-hint", reason)
    }
    pub(super) fn reject_stale_provider(&mut self) -> Result<()> {
        self.expect_provider_conflict = true;
        self.click("#btn-save-llm")?;
        self.text("#toast-container", "配置已在其他窗口更改")?;
        if self.expect_provider_conflict {
            return Err("Expected a guarded model update to return a revision conflict".into());
        }
        Ok(())
    }
    pub(super) fn rejected_message(
        &mut self,
        draft: &str,
        selector: &str,
        reason: &str,
    ) -> Result<()> {
        self.fill("#chat-input", draft)?;
        self.expect_chat_error = true;
        self.click("#send-btn")?;
        self.text(selector, reason)?;
        if self.expect_chat_error {
            return Err("Expected a server-side chat rejection".into());
        }
        self.value("#chat-input", draft)
    }

    pub(super) fn check_stream(
        &mut self,
        expected_count: usize,
        compact: bool,
        parent: Option<&str>,
    ) -> Result<String> {
        let end = Instant::now() + WAIT;
        while self.finished.len() < expected_count && Instant::now() < end {
            self.call(
                "Runtime.evaluate",
                json!({"expression":"document.readyState"}),
            )?;
            thread::sleep(POLL);
        }
        if self.finished.len() != expected_count {
            return Err(format!(
                "Expected {expected_count} completed NDJSON replies, got {}",
                self.finished.len()
            )
            .into());
        }
        let sent = self.call(
            "Network.getRequestPostData",
            json!({"requestId":self.finished.last()}),
        )?;
        let payload: Value = serde_json::from_str(
            sent["postData"]
                .as_str()
                .ok_or("Missing chat request body")?,
        )?;
        if payload["conversation"].get("cursor") != Some(&json!(parent)) {
            return Err(format!("Chat stream {expected_count} followed the wrong branch").into());
        }
        if payload.get("page").is_some()
            && payload["conversation"]["imported_at"]
                .as_str()
                .is_none_or(str::is_empty)
        {
            return Err("Reader request did not identify the open paper import".into());
        }
        let data = self.call(
            "Network.getResponseBody",
            json!({"requestId":self.finished.last()}),
        )?;
        let body = data["body"].as_str().ok_or("Missing response body")?;
        let text = if data["base64Encoded"] == true {
            String::from_utf8(STANDARD.decode(body)?)?
        } else {
            body.to_owned()
        };
        let frames = text
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let phases = frames
            .iter()
            .take_while(|f| f["type"] == "phase")
            .filter_map(|f| f["phase"].as_str())
            .collect::<Vec<_>>();
        let mut expected = vec!["retrieving", "generating", "receiving", "reviewing"];
        if compact {
            expected.push("compacting");
        }
        let delta = frames.len() > phases.len() + 1
            && frames[phases.len()..frames.len() - 1]
                .iter()
                .all(|f| f["type"] == "delta" && f["text"].as_str().is_some_and(|s| !s.is_empty()));
        let done = frames.iter().filter(|f| f["type"] == "done").count() == 1
            && frames
                .last()
                .is_some_and(|f| f["type"] == "done" && f["result"]["status"] == "success");
        if !text.ends_with('\n')
            || !done
            || !delta
            || phases != expected
            || frames
                .iter()
                .take(phases.len())
                .any(|frame| frame.as_object().is_none_or(|obj| obj.len() != 2))
        {
            return Err(format!("Incomplete chat stream {expected_count}: phases={phases:?}, delta={delta}, done={done}").into());
        }
        frames
            .last()
            .and_then(|frame| frame["result"]["context"]["cursor"].as_str())
            .filter(|cursor| !cursor.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| "Missing conversation cursor".into())
    }

    fn eval(&mut self, expression: &str) -> Result<Value> {
        let data = self.call(
            "Runtime.evaluate",
            json!({"expression":expression,"returnByValue":true,"userGesture":true}),
        )?;
        if let Some(e) = data.get("exceptionDetails") {
            return Err(format!("DOM operation failed: {}", e["exception"]["description"]).into());
        }
        Ok(data["result"]["value"].clone())
    }

    fn locator(selector: &str) -> String {
        let (root, css) = if let Some(css) = selector.strip_prefix("stats:") {
            (
                "document.querySelector('#statistics-dialog > div')?.shadowRoot",
                css,
            )
        } else {
            ("document", selector)
        };
        format!("{root}?.querySelector({})", json!(css))
    }
    pub(super) fn until(&mut self, selector: &str, test: &str) -> Result<()> {
        let end = Instant::now() + WAIT;
        let expr = format!("(e=>Boolean({test}))({})", Self::locator(selector));
        loop {
            if self.eval(&expr)? == true {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err(format!("Timeout: {selector} expected {test}").into());
            }
            thread::sleep(POLL);
        }
    }
    pub(super) fn archive_id(&mut self) -> Result<String> {
        self.eval("document.querySelector('#archive-list [data-archive]')?.dataset.archive")?
            .as_str()
            .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_owned)
            .ok_or_else(|| "Missing archive identity".into())
    }
    pub(super) fn text(&mut self, selector: &str, contains: &str) -> Result<()> {
        self.until(
            selector,
            &format!("e?.textContent.includes({})", json!(contains)),
        )
    }
    pub(super) fn value(&mut self, selector: &str, value: &str) -> Result<()> {
        self.until(selector, &format!("e?.value==={}", json!(value)))
    }
    pub(super) fn count(&mut self, selector: &str, count: usize) -> Result<()> {
        self.until(
            "body",
            &format!("e?.querySelectorAll({}).length==={count}", json!(selector)),
        )
    }

    /// Dispatch only synthetic paste payloads. Never read or replace the host clipboard.
    pub(super) fn secret_input(&mut self, selector: &str) -> Result<()> {
        self.until(selector, "e?.type === 'password' && !e.disabled")?;
        let probe = format!(
            r#"(e=>{{
                const original = e.value;
                const paste = sample => {{
                    const data = new DataTransfer();
                    data.setData('text/plain', sample);
                    return e.dispatchEvent(new ClipboardEvent('paste', {{
                        clipboardData:data, bubbles:true, cancelable:true
                    }}));
                }};
                return paste('synthetic-single-line\r\n') &&
                    !paste('synthetic-first\r\nsynthetic-second') &&
                    e.value === original && !document.body.innerText.includes('synthetic-second');
            }})({})"#,
            Self::locator(selector)
        );
        if self.eval(&probe)? != true {
            return Err(
                "The password field accepted a multi-line paste or changed its existing input"
                    .into(),
            );
        }
        Ok(())
    }
    fn click_point(&mut self, selector: &str) -> Result<Value> {
        self.until(
            selector,
            "e?.getClientRects().length && !e.matches(':disabled')",
        )?;
        // While details panels animate, descendants can have layout boxes
        // before the browser can hit-test them. Never click through a panel.
        let expr = format!(
            "(e=>{{if(!e||e.matches(':disabled'))return null;e.scrollIntoView({{block:'center',inline:'nearest',behavior:'instant'}});const r=e.getBoundingClientRect(),x=r.x+r.width/2,y=r.y+r.height/2;return e.contains(e.getRootNode().elementFromPoint(x,y))?[x,y]:null}})({})",
            Self::locator(selector)
        );
        let until = Instant::now() + WAIT;
        loop {
            let pos = self.eval(&expr)?;
            if pos.is_array() {
                return Ok(pos);
            }
            if Instant::now() >= until {
                return Err(format!("Element is occluded: {selector}").into());
            }
            thread::sleep(POLL);
        }
    }
    fn mouse_button(&mut self, p: &Value, action: &str) -> Result<()> {
        self.call(
            "Input.dispatchMouseEvent",
            json!({"type":action,"x":p[0],"y":p[1],"button":"left","clickCount":1}),
        )?;
        Ok(())
    }

    fn dispatch_click(&mut self, p: &Value) -> Result<()> {
        self.mouse_button(p, "mousePressed")?;
        self.mouse_button(p, "mouseReleased")
    }

    pub(super) fn click(&mut self, selector: &str) -> Result<()> {
        let point = self.click_point(selector)?;
        self.dispatch_click(&point)
    }

    pub(super) fn fill(&mut self, selector: &str, value: &str) -> Result<()> {
        self.until(
            selector,
            "e?.getClientRects().length && !e.matches(':disabled') && !e.readOnly",
        )?;
        let expr = format!(
            "(e=>{{e.focus();e.value={};e.dispatchEvent(new Event('input',{{bubbles:true}}));e.dispatchEvent(new Event('change',{{bubbles:true}}))}})({})",
            json!(value),
            Self::locator(selector)
        );
        self.eval(&expr)?;
        Ok(())
    }
    pub(super) fn retain_node(&mut self, selector: &str) -> Result<String> {
        self.call(
            "Runtime.evaluate",
            json!({"expression":Self::locator(selector)}),
        )?["result"]["objectId"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("Missing node: {selector}").into())
    }
    /// A workspace change detaches the old form. Follow its original element,
    /// not the new form's identically named status field.
    pub(super) fn await_retained_text(&mut self, id: String, text: &str) -> Result<()> {
        let end = Instant::now() + WAIT;
        let result = loop {
            let response = match self.call("DOM.getOuterHTML", json!({"objectId":id})) {
                Ok(response) => response,
                Err(error) => break Err(error),
            };
            if response["outerHTML"]
                .as_str()
                .is_some_and(|html| html.contains(text))
            {
                break Ok(());
            }
            if Instant::now() >= end {
                break Err(format!("Detached status did not contain {text}").into());
            }
            thread::sleep(POLL);
        };
        self.call("Runtime.releaseObject", json!({"objectId":id}))?;
        result
    }
    pub(super) fn upload(&mut self, selector: &str, file: &Path) -> Result<()> {
        // DOM.querySelector on the document cannot traverse the statistics
        // dialog's shadow root. Bind the real file input, never a synthetic File.
        if selector.starts_with("stats:") {
            self.until(selector, "e?.type==='file' && !e.disabled")?;
            let id = self.retain_node(selector)?;
            let result = self.call(
                "DOM.setFileInputFiles",
                json!({"objectId":id,"files":[file]}),
            );
            self.call("Runtime.releaseObject", json!({"objectId":id}))?;
            result?;
            return Ok(());
        }
        let dom = self.call("DOM.getDocument", json!({"depth":0}))?;
        let node = self.call(
            "DOM.querySelector",
            json!({"nodeId":dom["root"]["nodeId"],"selector":selector}),
        )?;
        self.call(
            "DOM.setFileInputFiles",
            json!({"nodeId":node["nodeId"],"files":[file]}),
        )?;
        Ok(())
    }
    pub(super) fn select_text(&mut self, selector: &str) -> Result<()> {
        self.eval(&format!(
            "getSelection().selectAllChildren({})",
            Self::locator(selector)
        ))?;
        Ok(())
    }
    pub(super) fn select_reader_space(&mut self) -> Result<()> {
        if self.eval(
            "(() => {
                const text = document.getElementById('reader-text');
                const walker = document.createTreeWalker(text, NodeFilter.SHOW_TEXT);
                for (let node = walker.nextNode(); node; node = walker.nextNode()) {
                    const start = node.data.indexOf(' ');
                    if (start < 0) continue;
                    getSelection().setBaseAndExtent(node, start, node, start + 1);
                    return getSelection().toString() === ' ';
                }
                return false;
            })()",
        )? != true
        {
            return Err("No whitespace in the reader fixture".into());
        }
        Ok(())
    }
    pub(super) fn key(&mut self, key: &str, modifiers: u8) -> Result<()> {
        // A native button's default Enter activation needs a character event.
        // rawKeyDown alone exercises handlers but never triggers the click.
        if key == "Enter" && modifiers == 0 {
            return self.enter();
        }
        let code = match key {
            "Escape" => 27,
            "Enter" => 13,
            "d" => 68,
            "f" => 70,
            "k" => 75,
            "q" => 81,
            "s" => 83,
            "3" => 51,
            "5" => 53,
            "Tab" => 9,
            "Home" => 36,
            "ArrowUp" => 38,
            "ArrowDown" => 40,
            _ => return Err("Unknown test key".into()),
        };
        for action in ["rawKeyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                json!({"type":action,"key":key,"modifiers":modifiers,"windowsVirtualKeyCode":code}),
            )?;
        }
        Ok(())
    }
    pub(super) fn mobile_viewport(&mut self, size: Option<(u32, u32)>) -> Result<()> {
        if let Some((width, height)) = size {
            self.call(
                "Emulation.setDeviceMetricsOverride",
                json!({"width":width,"height":height,"deviceScaleFactor":1,"mobile":true}),
            )?;
        } else {
            self.call("Emulation.clearDeviceMetricsOverride", json!({}))?;
        }
        Ok(())
    }

    pub(super) fn reload(&mut self) -> Result<()> {
        self.expect_navigation(|page| {
            page.call("Page.reload", json!({"ignoreCache":true}))?;
            Ok(())
        })?;
        self.until("#global-ws-select", "e?.options.length===2 && e.value===''")
    }
    fn enter(&mut self) -> Result<()> {
        self.call("Input.dispatchKeyEvent",json!({"type":"keyDown","key":"Enter","code":"Enter","text":"\r","windowsVirtualKeyCode":13}))?;
        self.call(
            "Input.dispatchKeyEvent",
            json!({"type":"keyUp","key":"Enter","code":"Enter","windowsVirtualKeyCode":13}),
        )?;
        Ok(())
    }
    pub(super) fn focus(&mut self, selector: &str) -> Result<()> {
        self.until(
            selector,
            "e?.getClientRects().length && !e.matches(':disabled')",
        )?;
        self.eval(&format!("{}.focus()", Self::locator(selector)))?;
        self.until(selector, "e===document.activeElement")
    }
    pub(super) fn insert(&mut self, text: &str) -> Result<()> {
        self.call("Input.insertText", json!({"text":text}))?;
        Ok(())
    }
    pub(super) fn compose(&mut self, text: &str) -> Result<()> {
        self.call(
            "Input.imeSetComposition",
            json!({"text":"zhongwen","selectionStart":8,"selectionEnd":8}),
        )?;
        self.insert(text)
    }
    pub(super) fn ime_enter(&mut self) -> Result<()> {
        for kind in ["rawKeyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                json!({"type":kind,"key":"Enter","code":"Enter","windowsVirtualKeyCode":229}),
            )?;
        }
        Ok(())
    }
    /// If a regression tries to search online, stop at the browser's request
    /// stage. The disposable service must never forward a test to a provider.
    pub(super) fn check_search_ime(&mut self) -> Result<()> {
        let url = format!("{}/api/v1/papers/search*", self.origin);
        self.enable_fetch(&url, "Request")?;
        self.ime_enter()?;
        self.until("#paper-search-results", "e && !e.textContent")?;
        self.until("#btn-run-paper-search", "e && !e.disabled")?;
        self.call("Fetch.disable", json!({}))?;
        Ok(())
    }
    pub(super) fn reject_reload(&mut self) -> Result<()> {
        self.cancel_reload = Some(false);
        self.call("Page.reload", json!({"ignoreCache":true}))?;
        let end = Instant::now() + WAIT;
        while self.cancel_reload != Some(true) && Instant::now() < end {
            self.eval("document.readyState")?;
            thread::sleep(POLL);
        }
        if self.cancel_reload.take() != Some(true) {
            return Err("Expected a real beforeunload prompt".into());
        }
        Ok(())
    }
    pub(super) fn cancel_paper_upload(&mut self, workspace: &str) -> Result<()> {
        let path = format!(
            "{}/api/v1/workspaces/{workspace}/papers/upload*",
            self.origin
        );
        self.enable_fetch(&path, "Request")?;
        self.click("#btn-save-paper")?;
        self.until("#btn-save-paper", "e?.disabled")?;
        self.text("#btn-cancel-paper", "停止导入")?;
        let end = Instant::now() + WAIT;
        while !self.held_upload && Instant::now() < end {
            self.eval("document.readyState")?;
            thread::sleep(POLL);
        }
        if !self.held_upload {
            return Err("Paper upload did not reach the request stage".into());
        }
        self.click("#btn-cancel-paper")?;
        self.text("#paper-import-status", "论文列表已刷新")?;
        self.call("Fetch.disable", json!({}))?;
        self.held_upload = false;
        self.until("#btn-save-paper", "e && !e.disabled")?;
        self.text("#btn-cancel-paper", "取消")?;
        self.until("#paper-file", "e?.files.length===1")
    }

    /// Return the same paper, page count and title with a changed import
    /// timestamp, without replacing the fixture file or changing the library.
    pub(super) fn stale_archive_paper(&mut self) -> Result<()> {
        let path = format!("{}/api/v1/workspaces/demo/papers/*", self.origin);
        self.enable_fetch(&path, "Response")?;
        self.click(".app-dialog .btn-primary")?;
        self.wait_for_intercept("No paper recheck before creating an archive draft")?;
        let id = self.held_request.take().ok_or("Missing paper request")?;
        let reply = self.call("Fetch.getResponseBody", json!({"requestId":id}))?;
        let body = reply["body"].as_str().ok_or("Missing paper metadata")?;
        let mut paper: Value = if reply["base64Encoded"] == true {
            serde_json::from_slice(&STANDARD.decode(body)?)?
        } else {
            serde_json::from_str(body)?
        };
        if !paper["imported_at"].is_string() || !paper["id"].is_string() {
            return Err("Expected paper metadata".into());
        }
        paper["imported_at"] = json!("replacement-import");
        self.call(
            "Fetch.fulfillRequest",
            json!({
                "requestId":id, "responseCode":200,
                "responseHeaders":[{"name":"Content-Type","value":"application/json"}],
                "body":STANDARD.encode(serde_json::to_vec(&paper)?)
            }),
        )?;
        self.call("Fetch.disable", json!({}))?;
        Ok(())
    }

    pub(super) fn hold_note_save(&mut self, workspace: &str) -> Result<()> {
        let path = format!("{}/api/v1/workspaces/{workspace}/experiences", self.origin);
        self.note_save = Some(NoteSave {
            url: path.clone(),
            network_id: None,
        });
        self.enable_fetch(&path, "Request")?;
        self.until("#exp-summary", "e === document.activeElement")?;
        self.key("Enter", 2)?;
        self.wait_for_intercept("No note POST was intercepted after Ctrl+Enter")?;
        self.until("#btn-save-experience", "e?.disabled")?;
        // Pause the *same* request again after the server has committed it.
        // A disabled button alone only tells us that a handler was entered.
        let id = self.held_request.take().ok_or("Missing note submission")?;
        self.call(
            "Fetch.continueRequest",
            json!({"requestId":id, "interceptResponse":true}),
        )?;
        self.wait_for_intercept("Note POST did not reach the response stage")?;
        self.until("#btn-save-experience", "e?.disabled")
    }
    pub(super) fn release_note(&mut self) -> Result<()> {
        self.release_intercept()?;
        self.note_save = None;
        self.until("#btn-save-experience", "e && !e.disabled")
    }
    pub(super) fn hold_template_write(&mut self) -> Result<()> {
        let path = format!("{}/api/v1/self-evolution/generate", self.origin);
        self.enable_fetch(&path, "Response")?;
        self.click("#btn-save-artifact")?;
        self.wait_for_intercept("Template write did not reach the response stage")
    }

    pub(super) fn fail_template_refresh(&mut self) -> Result<()> {
        self.fail_refresh(
            "/api/v1/self-evolution?workspace_id=second",
            "#btn-save-artifact",
            "模板已保存，列表未更新",
        )
    }

    pub(super) fn fail_note_refresh(&mut self, workspace: &str) -> Result<()> {
        self.fail_refresh(
            &format!("/api/v1/workspaces/{workspace}/experiences?include_general=true"),
            "#btn-save-experience",
            "笔记已保存，列表未更新",
        )
    }

    pub(super) fn fail_deleted_note_refresh(&mut self, workspace: &str) -> Result<()> {
        self.fail_refresh(
            &format!("/api/v1/workspaces/{workspace}/experiences?include_general=true"),
            ".app-dialog .btn-danger",
            "笔记已删除，列表未更新",
        )
    }

    fn pause_get(&mut self, route: &str) -> Result<()> {
        let path = format!("{}{route}", self.origin);
        self.expected_get = Some(path.clone());
        self.enable_fetch(&path, "Response")
    }

    pub(super) fn open_during_paper_refresh(&mut self, workspace: &str) -> Result<()> {
        self.pause_get(&format!("/api/v1/workspaces/{workspace}/papers"))?;
        self.click("[data-tab=papers]")?;
        self.wait_for_intercept("Missing paper list refresh")?;
        self.until("#paper-tbody", "e.ariaBusy === 'true'")?;
        self.text(".reader-link", "report")?;
        let point = self.click_point(".reader-link")?;
        self.mouse_button(&point, "mousePressed")?;
        self.release_intercept()?;
        self.until("#paper-tbody", "e.ariaBusy === 'false'")?;
        self.mouse_button(&point, "mouseReleased")?;
        self.until("#paper-reader", "e.open")
    }

    pub(super) fn hold_note_source(
        &mut self,
        workspace: &str,
        id: &str,
        revision: u64,
    ) -> Result<()> {
        self.pause_get(&format!(
            "/api/v1/workspaces/{workspace}/experiences/{id}/source?revision={revision}&include_page=true"
        ))?;
        self.click("[data-action=source-experience]")?;
        self.wait_for_intercept("No revision-bound source lookup")
    }

    fn fail_refresh(&mut self, route: &str, save: &str, message: &str) -> Result<()> {
        self.pause_get(route)?;
        self.click(save)?;
        self.wait_for_intercept("No list refresh after a committed write")?;
        let id = self.held_request.take().ok_or("Missing list response")?;
        self.call(
            "Fetch.failRequest",
            json!({"requestId":id,"errorReason":"Failed"}),
        )?;
        self.call("Fetch.disable", json!({}))?;
        self.text("#toast-container", message)
    }

    /// Arrange for the note list to arrive after the pointer has settled
    /// over Save. The original screen coordinate must still hit that button.
    pub(super) fn resume_note_and_save(&mut self, ws: &str, text: &str, title: &str) -> Result<()> {
        self.pause_get(&format!(
            "/api/v1/workspaces/{ws}/experiences?include_general=true"
        ))?;
        self.fill("#exp-ws-select", ws)?;
        self.value("#exp-summary", text)?;
        self.until("#exp-scope", "e?.disabled")?;
        self.wait_for_intercept("The restored editor did not reload its note list")?;
        let selector = "#btn-save-experience";
        let point = self.click_point(selector)?;
        self.release_intercept()?;
        self.text("#experience-tbody", title)?;
        let hit = self.eval(&format!(
            "document.elementFromPoint({},{})?.closest('button')?.id",
            point[0], point[1]
        ))?;
        if hit != "btn-save-experience" {
            let after = self.eval(
                "document.querySelector('#btn-save-experience').getBoundingClientRect().toJSON()",
            )?;
            return Err(format!("Note list displaced Save from {point} to {after}").into());
        }
        // The next GET cannot be used to satisfy the immediate View check.
        self.pause_get(&format!(
            "/api/v1/workspaces/{ws}/experiences?include_general=true"
        ))?;
        self.dispatch_click(&point)?;
        self.wait_for_intercept("Missing note list refresh after the saved edit")
    }
    pub(super) fn hold_figure_response(&mut self) -> Result<()> {
        let url = format!("{}/api/v1/figure", self.origin);
        self.enable_fetch(&url, "Response")?;
        self.click("stats:#sample button.primary")?;
        self.wait_for_intercept("No chart response to hold")
    }
    /// Run both event handlers in one task, before a File read can resolve.
    pub(super) fn inspect_then_switch(&mut self, workspace: &str) -> Result<()> {
        self.until(
            "stats:#inspect-run",
            "e && !e.disabled && e.getClientRects().length",
        )?;
        let run = Self::locator("stats:#inspect-run");
        let status = Self::locator("stats:#inspect-result");
        let workspace = json!(workspace);
        let started = self.eval(&format!(
            "{run}.click(); {run}.disabled && {status}.textContent.includes('正在检查') &&
            (document.querySelector('#statistics-dialog').close(),
             document.querySelector('#global-ws-select').value={workspace},
             document.querySelector('#global-ws-select').dispatchEvent(new Event('change',{{bubbles:true}})))"
        ))?;
        if started != true {
            return Err("Inspection did not start before switching workspace".into());
        }
        Ok(())
    }
    pub(super) fn hold_external_preflight(&mut self, ws: &str, stage: &str) -> Result<()> {
        let path = format!(
            "{}/api/v1/workspaces/{ws}/external-tools/python/chart/prepare",
            self.origin
        );
        if stage == "Request" {
            self.reject_preflight = Some(path.clone());
        }
        self.enable_fetch(&path, stage)?;
        self.click(".app-dialog .btn-primary")?;
        self.wait_for_intercept("External preflight was not observed")
    }
    fn wait_for_intercept(&mut self, message: &'static str) -> Result<()> {
        let end = Instant::now() + WAIT;
        while self.held_request.is_none() && Instant::now() < end {
            self.eval("document.readyState")?;
            thread::sleep(POLL);
        }
        if self.held_request.is_none() {
            return Err(message.into());
        }
        Ok(())
    }
    pub(super) fn release_intercept(&mut self) -> Result<()> {
        let id = self
            .held_request
            .take()
            .ok_or("No intercepted request is pending")?;
        let method = if self.reject_preflight.is_some() {
            "Fetch.continueRequest"
        } else {
            "Fetch.continueResponse"
        };
        self.call(method, json!({"requestId":id}))?;
        self.call("Fetch.disable", json!({}))?;
        Ok(())
    }
    pub(super) fn diagnostics(&mut self) {
        for selector in [
            "stats:#error",
            "stats:#inspect-result",
            "stats:#inspect-run",
        ] {
            if let Ok(Value::String(text)) = self.eval(&format!(
                "{}?.textContent?.slice(0,140)",
                Self::locator(selector)
            )) {
                crate::diagnostic::error("BROWSER_CHART_STATE", format_args!("{selector} {text}"));
            }
        }
        if let Ok(state)=self.eval("[document.title,document.readyState,document.querySelector('.tab-btn.active')?.dataset.tab]") {
            crate::diagnostic::error("BROWSER_PAGE_FAILED", state);
        }
        if let Ok(state)=self.eval("['#status-text','#chat-hint','#reader-feedback','#reader-page-status','#reader-bookmark-status','#record-state','#toast-container'].map(k=>[k,document.querySelector(k)?.textContent?.slice(0,130)]).concat([['active',document.activeElement?.id]])") {
            crate::diagnostic::error("BROWSER_STATE_INVALID", state);
        }
    }
    pub(super) fn close(&mut self) {
        let _ = self.call("Browser.close", json!({}));
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until && matches!(self.chrome.0.try_wait(), Ok(None)) {
            thread::sleep(POLL);
        }
    }
}
