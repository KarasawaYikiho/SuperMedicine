use super::protocol::*;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use std::io;
use std::process::ExitCode;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

const HEAP_BUDGET: usize = 256 * 1024 * 1024;

// Independently verify the same object and generation used by the text index.
// Drop the extraction backend's temporary copy before invoking the renderer.
fn indexed_object(request: Request, bytes: &[u8]) -> Option<(u32, u16)> {
    let mut doc = pdf_extract::Document::load_mem(bytes).ok()?;
    if doc.is_encrypted() {
        doc.decrypt("").ok()?;
    }
    let pages = crate::pdf::pages(&doc, crate::library::MAX_PAGES)?;
    if pages.len() != request.pages as usize {
        return None;
    }
    Some(pages.get(request.page.checked_sub(1)? as usize)?.id)
}

fn scale_for(request: Request, (w, h): (f32, f32)) -> Option<f32> {
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let scale = (request.edge as f32 / w.max(h)).min((MAX_PIXELS as f32 / (w * h)).sqrt());
    let width = (w * scale) as u32;
    let height = (h * scale) as u32;
    request.accepts(width, height).then_some(scale)
}

pub(super) fn render(request: Request, bytes: Vec<u8>) -> Option<Preview> {
    let expected = indexed_object(request, &bytes)?;
    let pdf = Pdf::new(bytes).ok()?;
    let pages = pdf.pages();
    if pages.len() != request.pages as usize {
        return None;
    }
    let page = pages.get(request.page.checked_sub(1)? as usize)?;
    let id = page.raw().obj_id()?;
    if id.obj_number != expected.0 || id.gen_number != i32::from(expected.1) {
        return None;
    }
    let scale = scale_for(request, page.render_dimensions())?;
    let warnings = Arc::new(AtomicU32::new(0));
    let mut settings = InterpreterSettings::default();
    let resolver = settings.font_resolver;
    let fonts = warnings.clone();
    settings.font_resolver = Arc::new(move |query| {
        // hayro also maps some unembedded names to Standard(..) directly.
        // The flag describes the source of glyphs, not a decoding failure.
        fonts.fetch_or(BUNDLED_FONT, Ordering::Relaxed);
        resolver(query)
    });
    let problems = warnings.clone();
    settings.warning_sink = Arc::new(move |_| {
        problems.fetch_or(INTERPRETER_WARNING, Ordering::Relaxed);
    });
    let image = hayro::render(
        page,
        &RenderCache::new(),
        &settings,
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let (w, h) = (u32::from(image.width()), u32::from(image.height()));
    if !request.accepts(w, h) {
        return None;
    }
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(image.data_as_u8_slice()).ok()?;
    writer.finish().ok()?;
    (png.len() <= MAX_PNG).then(|| Preview {
        warnings: warnings.load(Ordering::Relaxed),
        png,
    })
}

/// Internal binary entry only. No UI, user settings, path or auxiliary command.
pub fn worker_entry(heap: &cap::Cap<std::alloc::System>) -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.as_os_str() != super::WORKER_ARG {
        return None;
    }
    if args.next().is_some() || heap.set_limit(HEAP_BUDGET).is_err() {
        return Some(ExitCode::FAILURE);
    }
    Some(run())
}

fn run() -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    let Ok((request, bytes)) = Request::read(io::stdin().lock()) else {
        return ExitCode::FAILURE;
    };
    match render(request, bytes) {
        Some(preview) if preview.send(io::stdout().lock()).is_ok() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_rejects_nonfinite_and_degenerate_output() {
        let r = Request {
            page: 1,
            pages: 1,
            edge: 2048,
        };
        for size in [
            (f32::NAN, 2.),
            (1., f32::INFINITY),
            (0., 2.),
            (-1., 2.),
            (1., 1e10),
        ] {
            assert!(scale_for(r, size).is_none());
        }
        assert_eq!(scale_for(r, (1024., 128.)).unwrap(), 2.);
    }
}
