//! A desktop launch owns exactly one loopback listener for the life of the
//! window. The embedded renderer has no filesystem or command bridge.
use crate::app::{App, Error, Result};
use tokio::runtime::Runtime;

#[cfg(not(all(windows, feature = "desktop")))]
pub fn run(_: App, _: &Runtime) -> Result<()> {
    Err(Error::Invalid(
        "此平台请使用 supermedicine web 或 supermedicine tui。",
    ))
}

#[cfg(all(windows, feature = "desktop"))]
pub fn run(app: App, rt: &Runtime) -> Result<()> {
    use crate::web;
    use std::time::Duration;
    use tokio::sync::oneshot;

    let listener = rt.block_on(web::listen(0))?;
    let url = format!(
        "http://{}/",
        listener.local_addr().map_err(|_| Error::Internal)?
    );
    let (stop, rx) = oneshot::channel::<()>();
    let mut server = rt.spawn(web::serve(app, listener, async {
        let _ = rx.await;
    }));
    let ready = rt.block_on(async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| Error::Internal)?;
        let response = client
            .get(format!("{url}api/v1/health"))
            .header("X-SuperMedicine", "1")
            .send()
            .await
            .map_err(|_| Error::Internal)?;
        if !response.status().is_success() {
            return Err(Error::Internal);
        }
        let body = response
            .json::<serde_json::Value>()
            .await
            .map_err(|_| Error::Internal)?;
        if body["status"] != "ok" {
            return Err(Error::Internal);
        }
        Ok(())
    });
    let result = ready.and_then(|()| window(url, &server));
    let _ = stop.send(());
    let stopped = rt.block_on(async {
        match tokio::time::timeout(Duration::from_secs(4), &mut server).await {
            Ok(output) => output.map_err(|_| Error::Internal)?,
            Err(_) => {
                server.abort();
                Err(Error::Invalid(
                    "本地服务退出超时，未完成的问答可以稍后恢复。",
                ))
            }
        }
    });
    result.and(stopped)
}

#[cfg(all(windows, feature = "desktop"))]
fn window(url: String, server: &tokio::task::JoinHandle<Result<()>>) -> Result<()> {
    use std::time::{Duration, Instant};
    use tao::{
        dpi::LogicalSize,
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoop},
        platform::run_return::EventLoopExtRunReturn,
        window::WindowBuilder,
    };
    let mut events = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("SuperMedicine · 研究工作台")
        .with_visible(false)
        .with_inner_size(LogicalSize::new(1280., 840.))
        .with_min_inner_size(LogicalSize::new(540., 420.))
        .build(&events)
        .map_err(|_| Error::Invalid("无法打开桌面窗口，请检查桌面会话。"))?;
    let allowed = url.clone();
    let source = url.clone();
    let exit = events.create_proxy();
    // WebView2 otherwise attempts to create a profile beside the executable.
    // Honor WebView2's own profile override without creating an unused
    // directory in the signed-in user's profile during isolated runs.
    let cache = std::env::var_os("WEBVIEW2_USER_DATA_FOLDER")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            directories::ProjectDirs::from("org", "SuperMedicine", "SuperMedicine")
                .map(|dirs| dirs.cache_dir().join("webview2"))
        })
        .ok_or(Error::Internal)?;
    std::fs::create_dir_all(&cache).map_err(|_| Error::Internal)?;
    let mut context = wry::WebContext::new(Some(cache));
    let _view = wry::WebViewBuilder::new_with_web_context(&mut context)
        .with_url(&url)
        .with_incognito(true)
        .with_devtools(false)
        // WebView2's window.close() destroys the child view only. Forward a
        // single exact event from our own document to the parent window.
        .with_ipc_handler(move |request| {
            if request.body() == "supermedicine:close" && request.uri().to_string() == source {
                let _ = exit.send_event(());
            }
        })
        .with_navigation_handler(move |target| target.starts_with(&allowed))
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .build(&window)
        .map_err(|_| Error::Invalid("窗口初始化失败，请检查 Microsoft Edge WebView2 运行时。"))?;
    window.set_visible(true);
    let mut failed = false;
    events.run_return(|event, _, flow| {
        if server.is_finished() {
            failed = true;
            *flow = ControlFlow::Exit;
            return;
        }
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(1));
        if matches!(
            event,
            Event::UserEvent(())
                | Event::WindowEvent {
                    event: WindowEvent::CloseRequested | WindowEvent::Destroyed,
                    ..
                }
        ) {
            *flow = ControlFlow::Exit;
        }
    });
    if failed { Err(Error::Internal) } else { Ok(()) }
}

pub fn report_failure(message: &str) {
    #[cfg(all(windows, feature = "desktop"))]
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("SuperMedicine 无法启动")
        .set_description(message)
        .show();
    #[cfg(not(all(windows, feature = "desktop")))]
    eprintln!("{message}");
}
