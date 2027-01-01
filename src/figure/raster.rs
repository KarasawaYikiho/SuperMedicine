use std::{
    collections::BTreeSet,
    sync::{Arc, LazyLock},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use resvg::{
    tiny_skia::{Pixmap, Rect, Transform},
    usvg::{self, fontdb::Database},
};
use serde_json::{Value, json};
use skrifa::{FontRef, MetadataProvider};

use super::{Audit, Error, Journal, Result, Style, svg::Chart};

static FONTS: LazyLock<Arc<Database>> = LazyLock::new(|| {
    let mut database = Database::new();
    database.load_system_fonts();
    Arc::new(database)
});

/// Report actual CJK coverage rather than the requested fallback list. Do
/// not expose font paths or unrelated private information about this machine.
pub(super) fn fonts() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for face in FONTS.faces() {
        let Some((name, _)) = face.families.first() else {
            continue;
        };
        if names.contains(name) {
            continue;
        }
        let cjk = FONTS.with_face_data(face.id, |data, index| {
            FontRef::from_index(data, index).ok().is_some_and(|font| {
                let map = font.charmap();
                ['中', '文'].iter().all(|&c| map.map(c).is_some())
            })
        });
        if cjk == Some(true) {
            names.insert(name.clone());
        }
    }
    names
}

#[derive(Default)]
struct Layout {
    bounds: Vec<Rect>,
    missing: bool,
}
impl Layout {
    fn collect(&mut self, group: &usvg::Group) {
        for node in group.children() {
            match node {
                usvg::Node::Group(inner) => self.collect(inner),
                usvg::Node::Text(t) => {
                    self.bounds.push(t.abs_bounding_box());
                    self.missing |= t.layouted().is_empty()
                        || t.layouted()
                            .iter()
                            .flat_map(|s| &s.positioned_glyphs)
                            .any(|g| g.id.0 == 0 && !g.text.trim().is_empty());
                }
                _ => (),
            }
        }
    }
    fn audit(&self, tree: &usvg::Tree, audit: &mut Audit) {
        let size = tree.size();
        for (i, rect) in self.bounds.iter().enumerate() {
            if rect.left() < -0.5
                || rect.top() < -0.5
                || rect.right() > size.width() + 0.5
                || rect.bottom() > size.height() + 0.5
            {
                audit.issue(
                    "FAIL",
                    "存在越过画布边界的文字，请加大画布或缩短标题和标签。",
                );
            }
            if self.bounds[..i].iter().any(|other| {
                let w = rect.right().min(other.right()) - rect.left().max(other.left());
                let h = rect.bottom().min(other.bottom()) - rect.top().max(other.top());
                w > 0.75 && h > 0.75
            }) {
                audit.issue("FAIL", "文字边界发生重叠，请加大画布或缩短图例和刻度文字。");
            }
        }
    }
}

fn encode(image: &Pixmap, dpi: u32) -> Result<String> {
    let mut data = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut data, image.width(), image.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let ppm = (f64::from(dpi) / 0.0254).round() as u32;
        encoder.set_pixel_dims(Some(png::PixelDimensions {
            xppu: ppm,
            yppu: ppm,
            unit: png::Unit::Meter,
        }));
        let mut writer = encoder.write_header().map_err(|_| Error::Internal)?;
        // The SVG has a full opaque white background. Premultiplied channels
        // are ordinary RGBA here, even at antialiased edges.
        writer
            .write_image_data(image.data())
            .map_err(|_| Error::Internal)?;
        writer.finish().map_err(|_| Error::Internal)?;
    }
    Ok(STANDARD.encode(data))
}

pub(super) fn dimensions(style: &Style, dpi: u32) -> Result<(u32, u32)> {
    let w = (style.width_mm / 25.4 * f64::from(dpi)).round() as u32;
    let h = (style.height_mm / 25.4 * f64::from(dpi)).round() as u32;
    if u64::from(w) * u64::from(h) > 16_000_000 {
        return Err(Error::Invalid(
            "PNG 超过 1600 万像素，请减小尺寸或分辨率，或只导出 SVG。",
        ));
    }
    Ok((w, h))
}

pub(super) fn check(
    chart: &Chart,
    style: &Style,
    dpi: u32,
    png: bool,
    gray: bool,
    audit: &mut Audit,
    out: &mut Value,
) -> Result<()> {
    let opts = usvg::Options {
        dpi: 72.,
        ..Default::default()
    };
    let fonts = usvg::FontdbResolver::new(|| Arc::clone(&FONTS));
    let resolvers = usvg::Resolvers {
        font: &fonts,
        ..Default::default()
    };
    // Only parse our own fixed vocabulary, never a supplied SVG or file.
    let tree = usvg::Tree::from_str(&chart.svg, &opts, &resolvers).map_err(|_| Error::Internal)?;
    let mut layout = Layout::default();
    layout.collect(tree.root());
    let complete = layout.bounds.len() == chart.texts && !layout.missing;
    out["layout"] = json!({"text_nodes":chart.texts,"unique_characters":chart.glyphs.len(),
        "measured_nodes":layout.bounds.len(),"local_glyphs_available":complete});
    if !complete {
        audit.issue(
            if png || gray { "FAIL" } else { "WARN" },
            "本机字体无法完整呈现文字，请安装覆盖所需字符的字体后重新检查。",
        );
    }
    layout.audit(&tree, audit);
    if (!png && !gray) || audit.failed {
        return Ok(());
    }
    let (w, h) = dimensions(style, dpi)?;
    if dpi
        < if style.journal == Journal::Ieee {
            600
        } else {
            300
        }
    {
        audit.issue("WARN", "PNG 分辨率低于所选预设，当前图像适合预览。");
    }
    let mut image = Pixmap::new(w, h).ok_or(Error::Internal)?;
    image.fill(resvg::tiny_skia::Color::WHITE);
    let transform = Transform::from_scale(
        w as f32 / tree.size().width(),
        h as f32 / tree.size().height(),
    );
    resvg::render(&tree, transform, &mut image.as_mut());
    out["size_px"] = json!([w, h]);
    out["dpi"] = json!(dpi);
    if png {
        out["png_base64"] = json!(encode(&image, dpi)?);
    }
    if gray {
        for pixel in image.data_mut().as_chunks_mut::<4>().0 {
            let value = (0.2126 * f64::from(pixel[0])
                + 0.7152 * f64::from(pixel[1])
                + 0.0722 * f64::from(pixel[2]))
            .round() as u8;
            pixel[..3].fill(value);
        }
        out["grayscale_png_base64"] = json!(encode(&image, dpi)?);
    }
    Ok(())
}
