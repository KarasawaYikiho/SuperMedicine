//! The document view holds one local PNG. Search and quotes always address
//! the unchanged text layer, never the image or its alternative text.
use super::{Job, Key, Target, active, find, remember_top, view};
use crate::{api, dom::*};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, HtmlImageElement, Url};

const MIN_ZOOM: i32 = 75;
const MAX_ZOOM: i32 = 300;

pub(super) struct Layout {
    text: bool,
    zoom: i32,
    top: i32,
    left: i32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            text: false,
            zoom: 100,
            top: 0,
            left: 0,
        }
    }
}

impl Layout {
    pub(super) fn start_page(&mut self) {
        self.top = 0;
        self.left = 0;
    }

    fn original(&self, blank: bool, finding: bool, target: &Target) -> bool {
        !finding && !target.from_search && target.excerpt.is_empty() && (blank || !self.text)
    }
}

#[derive(Default)]
pub(super) struct Preview {
    pub(super) showing: bool,
    request: Option<Job>,
    image: Option<Image>,
}

impl Preview {
    pub(super) fn remember(&self, layout: &mut Layout) {
        if self.image.is_some() {
            let scroll = el("reader-scroll");
            layout.top = scroll.scroll_top();
            layout.left = scroll.scroll_left();
        }
    }
}

struct Image(String);
impl Drop for Image {
    fn drop(&mut self) {
        let _ = Url::revoke_object_url(&self.0);
    }
}

fn mode(original: bool) {
    hide("reader-preview", !original);
    hide("reader-sheet", original);
    hide("reader-font", original);
    hide("reader-zoom", !original);
    for (id, pressed) in [
        ("reader-original", original),
        ("reader-transcript", !original),
    ] {
        attr(
            &el(id),
            "aria-pressed",
            if pressed { "true" } else { "false" },
        );
    }
}

fn clear_image() {
    let image = el("reader-image");
    image.set_hidden(true);
    let _ = image.remove_attribute("src");
    let _ = image.remove_attribute("title");
    attr(&image, "alt", "");
    text("reader-preview-status", "");
    hide("reader-preview-retry", true);
    el("reader-scroll").set_scroll_left(0);
}

pub(super) fn reset() {
    hide("reader-original-title", false);
    hide("reader-views", true);
    loading();
}

pub(super) fn loading() {
    clear_image();
    mode(false);
    disable("reader-original", true);
    disable("reader-transcript", true);
}

pub(super) fn page_ready(target: &Target) {
    let finding = !el("reader-find").hidden();
    let Some((pdf, original)) = active(|r| {
        let blank = r.content.as_deref().is_none_or(|s| s.trim().is_empty());
        (
            r.format == "PDF",
            r.position.layout.original(blank, finding, target),
        )
    }) else {
        return;
    };
    hide("reader-original-title", pdf);
    hide("reader-views", !pdf);
    disable("reader-original", !pdf);
    disable("reader-transcript", !pdf);
    if pdf && original {
        show_original(false);
    }
}

pub(super) fn show_text() {
    let Some(Some(top)) = active(|r| {
        if r.format != "PDF" {
            return None;
        }
        r.position.layout.text = true;
        if !r.preview.showing {
            return None;
        }
        remember_top(r);
        r.preview = Preview::default();
        Some(r.position.top)
    }) else {
        return;
    };
    clear_image();
    mode(false);
    text("reader-selection-info", view::SELECT);
    super::bookmarks::controls();
    el("reader-scroll").set_scroll_top(top);
}

fn update_zoom(zoom: i32) {
    let size = format!("{zoom}%");
    let _ = el("reader-image")
        .style()
        .set_property("--page-zoom", &size);
    text("reader-zoom-fit", &size);
    disable("reader-zoom-out", zoom <= MIN_ZOOM);
    disable("reader-zoom-in", zoom >= MAX_ZOOM);
}

fn zoom(delta: i32) {
    let Some((old, new)) = active(|r| {
        let layout = &mut r.position.layout;
        let old = layout.zoom;
        layout.zoom = if delta == 0 {
            100
        } else {
            (old + delta).clamp(MIN_ZOOM, MAX_ZOOM)
        };
        (old, layout.zoom)
    }) else {
        return;
    };
    let scroll = el("reader-scroll");
    let ratio = f64::from(new) / f64::from(old);
    let center = |offset: i32, size: i32| {
        ((f64::from(offset) + f64::from(size) * 0.5) * ratio - f64::from(size) * 0.5).round() as i32
    };
    let x = center(scroll.scroll_left(), scroll.client_width());
    let y = center(scroll.scroll_top(), scroll.client_height());
    update_zoom(new);
    scroll.set_scroll_left(x);
    scroll.set_scroll_top(y);
}

async fn render(
    key: &Key,
    path: &str,
    signal: &AbortSignal,
) -> Result<(Image, api::PreviewQuality), JsValue> {
    // A cancelled page may still own the worker while its pipes close.
    let mut backoff = [80, 200, 400].into_iter();
    let (blob, quality) = loop {
        if signal.aborted() || !key.current() {
            return Err(JsValue::NULL);
        }
        match api::page_image(path, &key.instance, signal).await {
            Ok(data) => break data,
            Err(error) if api::Problem::Busy.matches(&error) => {
                let Some(ms) = backoff.next() else {
                    return Err(error);
                };
                let (done, wait) = futures_channel::oneshot::channel();
                delay(ms, move || {
                    let _ = done.send(());
                });
                let _ = wait.await;
            }
            Err(error) => return Err(error),
        }
    };
    if signal.aborted() || !key.current() {
        return Err(JsValue::NULL);
    }
    let image = Image(Url::create_object_url_with_blob(&blob)?);
    let node: HtmlImageElement = el("reader-image").unchecked_into();
    node.set_src(&image.0);
    JsFuture::from(node.decode())
        .await
        .map_err(|_| "无法显示此页，请重试。")?;
    Ok((image, quality))
}

fn failure(error: JsValue) {
    clear_image();
    text("reader-preview-status", &api::reason(&error));
    hide("reader-preview-retry", false);
}

fn show_original(explicit: bool) {
    if active(|r| {
        r.format == "PDF"
            && r.content.is_some()
            && r.preview.image.is_none()
            && r.preview.request.is_none()
    }) != Some(true)
    {
        return;
    }
    if !el("reader-find").hidden() {
        find::close(false);
    }
    let Some((key, path, page, zoom, blank, request)) = active(|r| {
        remember_top(r);
        r.preview.showing = true;
        r.selection.clear();
        if explicit {
            r.position.layout.text = false;
        }
        let page = r.position.page;
        let path = format!(
            "{}/pages/{page}/preview?imported_at={}",
            r.key.path(),
            encode(&r.position.imported)
        );
        let blank = r.content.as_deref().is_none_or(|s| s.trim().is_empty());
        (
            r.key.clone(),
            path,
            page,
            r.position.layout.zoom,
            blank,
            Job::begin(&mut r.preview.request),
        )
    }) else {
        return;
    };
    if let Ok(Some(selection)) = document().get_selection()
        && view::selection_range().is_some()
    {
        let _ = selection.remove_all_ranges();
    }
    mode(true);
    clear_image();
    update_zoom(zoom);
    text(
        "reader-selection-info",
        if blank {
            "本页没有可读文字"
        } else {
            "切换到文字可引用选文"
        },
    );
    text("reader-preview-status", "正在显示原版面…");
    view::ready();
    let signal = match request {
        Ok(signal) => signal,
        Err(error) => return failure(error),
    };
    task(async move {
        let result = render(&key, &path, &signal).await;
        if signal.aborted() || !key.current() {
            return Ok(());
        }
        active(|r| r.preview.request = None);
        match result {
            Err(error) => failure(error),
            Ok((image, quality)) => {
                let Some((top, left)) = active(|r| {
                    r.preview.image = Some(image);
                    (r.position.layout.top, r.position.layout.left)
                }) else {
                    return Ok(());
                };
                let node = el("reader-image");
                attr(&node, "alt", &format!("PDF 第 {page} 页"));
                let note = match quality {
                    api::PreviewQuality::Complete => "",
                    api::PreviewQuality::BundledFont => {
                        attr(&node, "title", "此页使用内置字体");
                        ""
                    }
                    api::PreviewQuality::Incomplete => "部分内容可能显示不全，可下载原件查看。",
                };
                text("reader-preview-status", note);
                node.set_hidden(false);
                let scroll = el("reader-scroll");
                scroll.set_scroll_top(top);
                scroll.set_scroll_left(left);
            }
        }
        Ok(())
    });
}

pub(super) fn mount() -> Ui {
    click("reader-original", || show_original(true))?;
    click("reader-transcript", show_text)?;
    click("reader-preview-retry", || show_original(false))?;
    click("reader-zoom-in", || zoom(25))?;
    click("reader-zoom-out", || zoom(-25))?;
    click("reader-zoom-fit", || zoom(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefer_layout_for_scans_and_text_for_matches() {
        let mut layout = Layout::default();
        let mut target = Target::default();
        assert!(layout.original(false, false, &target));
        assert!(!layout.original(true, true, &target));
        target.excerpt = "figure".into();
        assert!(!layout.original(false, false, &target));
        target.excerpt.clear();
        target.from_search = true;
        assert!(!layout.original(false, false, &target));
        target.from_search = false;
        layout.text = true;
        assert!(!layout.original(false, false, &target));
        assert!(layout.original(true, false, &target));
        layout.left = 160;
        layout.top = 70;
        layout.zoom = 175;
        layout.start_page();
        assert_eq!(
            (layout.top, layout.left, layout.zoom, layout.text),
            (0, 0, 175, true)
        );
    }
}
