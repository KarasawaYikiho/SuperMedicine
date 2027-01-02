//! Exercise the access gate with the disposable server and Chrome profile.
#[path = "../../../shared/loopback_certificate.rs"]
mod certificate;
use super::{Process, cdp::Page, isolated};
use crate::Result;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub(super) const TEST_TOKEN: &str = "SM-Dev-Local-Only-Authentication-Check-2027";

pub(super) fn run(app: &Path, chrome: &Path, dir: &Path, downloads: &Path) -> Result<()> {
    let exe = certificate::openssl().ok_or("OpenSSL is required for the HTTPS scenario")?;
    let (cert, key) = certificate::issue(exe, dir, "access")?;
    let public = certificate::command(exe)
        .args(["pkey", "-pubout", "-outform", "DER", "-in"])
        .arg(&key)
        .output()?;
    if !public.status.success() || public.stdout.is_empty() {
        return Err("Unable to identify the temporary certificate's public key".into());
    }
    let spki = Sha256::digest(&public.stdout).into();
    let token = dir.join("token");
    fs::write(&token, TEST_TOKEN)?;
    let mut cmd = isolated(app, dir);
    cmd.env("SM_DATA_DIR", dir.join("data"))
        .args([
            "web",
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--auth-token-file",
        ])
        .arg(&token)
        .arg("--tls-cert")
        .arg(&cert)
        .arg("--tls-key")
        .arg(&key);
    let mut server = Process::start(cmd, dir, "server.log")?;
    let port = server.wait_for("HTTPS workbench", || {
        let log = fs::read_to_string(dir.join("server.log")).ok()?;
        log.split_once("WEB_SERVER_STARTED: https://127.0.0.1:")?
            .1
            .split_whitespace()
            .next()?
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
    })?;
    let origin = format!("https://127.0.0.1:{port}");
    let mut page = Page::launch_https(chrome, dir, downloads, &origin, spki)?;
    let outcome = check(&mut page, &origin, dir, downloads);
    if outcome.is_err() {
        page.diagnostics();
    }
    page.close();
    drop(page);
    drop(server);
    if fs::read_to_string(dir.join("server.log"))?.contains(TEST_TOKEN) {
        return Err("The service logged a browser credential".into());
    }
    outcome
}

fn locked(page: &mut Page) -> Result<()> {
    page.until(
        "#access-key",
        "e?.type === 'password' && !e.name && !e.disabled && e.value === ''
            && e === document.activeElement && e.closest('dialog')?.open",
    )?;
    page.until("main", "e && !e.getClientRects().length")?;
    page.until(
        "html",
        "e.dataset.authRequired === 'true' && !e.hasAttribute('data-authenticated')",
    )
}

fn enter(page: &mut Page, key: &str) -> Result<()> {
    page.focus("#access-key")?;
    page.insert(key)?;
    page.key("Enter", 0)
}

fn login(page: &mut Page) -> Result<()> {
    enter(page, TEST_TOKEN)?;
    page.until(
        "#access-dialog",
        "e && !e.open && document.documentElement.hasAttribute('data-authenticated')",
    )?;
    page.value("#access-key", "")?;
    // Keep the key itself out of timeout diagnostics, including on failure.
    page.until(
        "html",
        "![e.outerHTML, location.href, document.cookie, JSON.stringify(localStorage),
            JSON.stringify(sessionStorage)].some(s => s.includes('SM-Dev-Local-Only-'))",
    )
}

fn check(page: &mut Page, origin: &str, dir: &Path, downloads: &Path) -> Result<()> {
    locked(page)?;
    page.mobile_viewport(Some((360, 600)))?;
    page.key("Escape", 0)?;
    locked(page)?;
    page.secret_input("#access-key")?;
    page.text("#access-status", "单行访问密钥")?;
    page.expect_access_denied();
    enter(page, &format!("{TEST_TOKEN}-wrong"))?;
    page.text("#access-status", "访问密钥无效")?;
    locked(page)?;
    page.check_workspace_creates(0)?;
    login(page)?;
    page.text("#status-text", "已连接")?;
    page.mobile_viewport(None)?;
    page.until("#drawer-menu", "e && !e.inert && innerWidth > 900")?;
    page.until("[data-tab=diagnose]", "e?.hidden")?;
    page.until("[data-tab=logs]", "e?.hidden")?;
    page.until("#stop-service", "e?.hidden")?;
    page.click("[data-tab=settings]")?;
    page.until("#settings-appearance", "e && !e.hidden")?;
    page.until("#settings-models", "e?.hidden")?;
    page.until("#settings-permissions", "e?.hidden")?;
    page.key("k", 2)?;
    page.until("#finder", "e?.open")?;
    page.count(
        "#finder [data-go=diagnose], #finder [data-go=logs], #finder [data-start=models]",
        0,
    )?;
    page.key("Escape", 0)?;
    page.until("#finder", "e && !e.open")?;

    // Cancelling logout preserves the draft. Confirming must discard it
    // without stopping the service or carrying the key across the reload.
    page.click("[data-tab=workspaces]")?;
    page.click("#btn-add-workspace")?;
    page.fill("#ws-name", "仅留在当前标签页的工作区草稿")?;
    page.click("#status-bar")?;
    page.click("#access-logout")?;
    page.text(".app-dialog", "未保存")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.value("#ws-name", "仅留在当前标签页的工作区草稿")?;
    page.focus("#ws-name")?;
    page.until("#connection", "!e.open")?;
    page.click("#status-bar")?;
    page.click("#access-logout")?;
    page.expect_navigation(|page| page.click(".app-dialog .btn-danger"))?;
    locked(page)?;
    login(page)?;
    page.text("#status-text", "已连接")?;
    page.value("#ws-name", "")?;

    super::scenario::open_workspace_list(page)?;
    page.click("#btn-add-workspace")?;
    page.fill("#ws-id", "https-test")?;
    page.fill("#ws-name", "登录失效时保留的草稿")?;
    page.expire_workspace_create()?;
    locked(page)?;
    login(page)?;
    page.value("#ws-id", "https-test")?;
    page.value("#ws-name", "登录失效时保留的草稿")?;
    page.text("#project-count", "0")?;
    page.check_workspace_creates(1)?;
    page.click("#btn-save-workspace")?;
    page.value("#global-ws-select", "https-test")?;
    page.text("#hero-title", "登录失效时保留的草稿")?;
    page.check_workspace_creates(2)?;

    let pdf = super::fixture::pdf();
    let path = dir.join("secure.pdf");
    fs::write(&path, &pdf)?;
    super::scenario::paper_drafts(page, &path, "https-test")?;
    page.upload("#paper-file", &path)?;
    page.click("#btn-save-paper")?;
    page.text("#paper-import-status", "已导入")?;
    page.count("#paper-tbody .reader-link", 1)?;
    page.click("[data-action=paper-export]")?;
    if super::scenario::download(downloads, "secure.pdf")? != pdf {
        return Err("The authenticated download changed the PDF".into());
    }
    page.click(".reader-link")?;
    page.text("#reader-text", "First")?;
    super::reader_layout::preview(page)?;
    page.fill("#reader-question", "这篇文献有哪些结果？")?;
    page.click("#reader-send")?;
    page.text("#reader-feedback", "服务器")?;
    page.until("#reader-settings", "e?.hidden")?;
    page.value("#reader-question", "这篇文献有哪些结果？")?;
    page.fill("#reader-question", "")?;
    page.click("#reader-close")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: expired write, manual retry, protected upload, PDF preview and original download"
    );

    page.click("[data-tab=experiments]")?;
    page.text("#record-context", "服务器")?;
    page.click("[data-tab=chat]")?;
    page.fill("#chat-input", "重新登录后仍可编辑的问题")?;
    page.expire_busy_chat()?;
    locked(page)?;
    login(page)?;
    page.text("#status-text", "已连接")?;
    page.value("#global-ws-select", "https-test")?;
    page.value("#chat-input", "重新登录后仍可编辑的问题")?;
    page.until("#send-btn", "e && !e.disabled && !e.hidden")?;
    page.fill("#chat-input", "统计分析期间保留这条草稿")?;
    page.click("[data-tab=tools]")?;
    page.text("#tools-execution-help", "服务器")?;
    page.click("#tab-tools a[href='/statistics']")?;
    page.until("#statistics-dialog", "e?.open && location.pathname === '/'")?;
    page.text("stats:.lede", "服务器")?;
    page.fill("stats:#values", "1\n2\n3")?;
    page.key("Escape", 0)?;
    page.until("#statistics-dialog", "e && !e.open")?;
    page.click("#open-statistics")?;
    page.value("stats:#values", "1\n2\n3")?;
    page.fill("stats:#values", "")?;
    page.key("Escape", 0)?;
    page.until("#statistics-dialog", "e && !e.open")?;
    page.click("[data-tab=chat]")?;
    page.value("#chat-input", "统计分析期间保留这条草稿")?;
    page.mobile_viewport(Some((320, 450)))?;
    page.until("#drawer-menu", "e.inert")?;
    super::navigation::drawer(page)?;
    page.mobile_viewport(None)?;
    page.until("#drawer-menu", "!e.inert && innerWidth > 900")?;
    page.value("#chat-input", "统计分析期间保留这条草稿")?;
    page.fill("#chat-input", "")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: protected reader, interrupted chat and shared in-page statistics"
    );

    page.navigate_local(&format!("{origin}/statistics"))?;
    locked(page)?;
    page.text("#access-title", "登录统计分析")?;
    login(page)?;
    page.click("#example")?;
    page.click("#sample button.primary")?;
    page.until("#download", "e && !e.disabled")?;
    page.reject_reload()?;
    page.until("#download", "e && !e.disabled")?;
    page.click("#access-logout")?;
    page.expect_navigation(|page| page.click(".app-dialog .btn-danger"))?;
    locked(page)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: access rejection, tab-only login, draft logout and standalone statistics"
    );
    Ok(())
}
