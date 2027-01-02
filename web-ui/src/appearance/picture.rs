//! Decode user-selected raster files locally and persist only a scaled JPEG.
use super::{document, theme::image_url, window};
use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{CanvasRenderingContext2d, File, HtmlCanvasElement, ImageBitmap};

const BAD: &str = "无法读取图片，请选择有效的 PNG、JPEG 或 WebP 文件。";
const SIZE: &str = "请选择 12 MiB 以内的 PNG、JPEG 或 WebP 图片。";
const TOO_LARGE: &str = "图片过大，请选择尺寸更小的图片。";
fn signature(header: &[u8], kind: &str) -> bool {
    match kind {
        "image/png" => header.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => header.starts_with(&[0xff, 0xd8, 0xff]),
        "image/webp" => header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WEBP"),
        _ => false,
    }
}
fn dimensions(width: u32, height: u32) -> (u32, u32) {
    let scale = 1.0_f64
        .min(1920.0 / f64::from(width))
        .min(1440.0 / f64::from(height));
    let resize = |n| (f64::from(n) * scale).round().max(1.0) as u32;
    (resize(width), resize(height))
}
fn encode(image: &ImageBitmap) -> Result<Option<String>, JsValue> {
    let canvas = document()?
        .create_element("canvas")?
        .dyn_into::<HtmlCanvasElement>()?;
    let (w, h) = dimensions(image.width(), image.height());
    canvas.set_width(w);
    canvas.set_height(h);
    let context = canvas
        .get_context("2d")?
        .ok_or(JsValue::NULL)?
        .dyn_into::<CanvasRenderingContext2d>()?;
    context.set_fill_style_str("#ffffff");
    context.fill_rect(0.0, 0.0, f64::from(w), f64::from(h));
    context.draw_image_with_image_bitmap_and_dw_and_dh(
        image,
        0.0,
        0.0,
        f64::from(w),
        f64::from(h),
    )?;
    for quality in [0.85, 0.68, 0.45] {
        let url =
            canvas.to_data_url_with_type_and_encoder_options("image/jpeg", &quality.into())?;
        if image_url(&url) {
            return Ok(Some(url));
        }
    }
    Ok(None)
}
pub(super) async fn read(file: File) -> Result<String, &'static str> {
    let kind = file.type_();
    if !matches!(kind.as_str(), "image/png" | "image/jpeg" | "image/webp")
        || file.size() > 12_582_912.0
    {
        return Err(SIZE);
    }
    let prefix = file.slice_with_f64_and_f64(0.0, 12.0).map_err(|_| BAD)?;
    let data = JsFuture::from(prefix.array_buffer())
        .await
        .map_err(|_| BAD)?;
    if !signature(&Uint8Array::new(&data).to_vec(), &kind) {
        return Err(BAD);
    }
    let loading = window()
        .and_then(|w| w.create_image_bitmap_with_blob(&file))
        .map_err(|_| BAD)?;
    let image = JsFuture::from(loading)
        .await
        .and_then(|v| v.dyn_into::<ImageBitmap>())
        .map_err(|_| BAD)?;
    let result = encode(&image);
    image.close();
    result.map_err(|_| BAD)?.ok_or(TOO_LARGE)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raster_type_and_bounds() {
        assert!(signature(b"RIFF1234WEBP", "image/webp"));
        assert!(signature(b"\x89PNG\r\n\x1a\n", "image/png"));
        assert!(signature(b"\xff\xd8\xff", "image/jpeg"));
        assert!(!signature(b"\xff\xd8\xff", "image/png"));
        assert!(!signature(b"<svg>", "image/png"));
        assert!(!signature(b"RIFFWEBP", "image/webp"));
        assert_eq!(dimensions(3840, 2160), (1920, 1080));
        assert_eq!(dimensions(1800, 3600), (720, 1440));
        assert_eq!(dimensions(200, 100), (200, 100));
        assert_eq!(dimensions(1, 65535), (1, 1440));
    }
}
