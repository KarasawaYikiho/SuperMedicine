use super::{Audit, INVALID, Result, Value, json};
use quick_xml::{XmlVersion, events::Event};

pub(super) fn inspect(format: &str, data: &[u8], out: &mut Value, audit: &mut Audit) -> Result<()> {
    match format {
        "pdf" => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pdf(data, out, audit)))
            .map_err(|_| INVALID)?,
        "svg" => svg(data, out, audit),
        "eps" => eps(data, out, audit),
        _ => Err(INVALID),
    }
}

fn inches(value: &str) -> Result<Option<f64>> {
    let value = value.trim();
    let (s, factor) = ["mm", "cm", "in", "pt", "px", "pc", "%"]
        .iter()
        .zip([1. / 25.4, 1. / 2.54, 1., 1. / 72., 1. / 96., 1. / 6., 0.])
        .find_map(|(unit, f)| value.strip_suffix(unit).map(|s| (s, f)))
        .unwrap_or((value, 1. / 96.));
    let v = s.trim().parse::<f64>().map_err(|_| INVALID)?;
    if !v.is_finite() || v <= 0. || v > 1e8 {
        return Err(INVALID);
    }
    Ok((factor != 0.).then_some(v * factor))
}

// Passive XML inspection only. No image, font, stylesheet or URL is resolved.
fn svg(data: &[u8], out: &mut Value, audit: &mut Audit) -> Result<()> {
    let text = std::str::from_utf8(data)
        .map_err(|_| INVALID)?
        .trim_start_matches('\u{feff}');
    if text.contains('\0') || text.contains("<!ENTITY") {
        return Err(INVALID);
    }
    let mut reader = quick_xml::Reader::from_str(text);
    reader.config_mut().trim_text(true);
    let (mut root, mut depth, mut nodes, mut drawings) = (false, 0_usize, 0_usize, 0_usize);
    let mut dims = [None; 2];
    let mut raster_count = 0;
    let mut text_count = 0;
    loop {
        let event = reader.read_event().map_err(|_| INVALID)?;
        let open = matches!(event, Event::Start(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                nodes += 1;
                let local = tag.local_name();
                let name = local.as_ref();
                if depth >= 96 || nodes > 50_000 || depth == 0 && (root || name != "svg") {
                    return Err(INVALID);
                }
                if depth == 0 {
                    root = true;
                }
                match name {
                    "script" | "foreignObject" => {
                        audit.issue("FAIL", "SVG 含可执行或外部文档内容，未执行或显示。")
                    }
                    "image" => {
                        raster_count += 1;
                        drawings += 1;
                        audit.issue("WARN", "SVG 内含图像，请确认位图的分辨率。");
                    }
                    "text" => {
                        text_count += 1;
                        drawings += 1;
                    }
                    "circle" | "ellipse" | "line" | "polygon" | "polyline" | "path" | "rect"
                    | "use" => drawings += 1,
                    _ => (),
                }
                for (i, attr) in tag.attributes().enumerate() {
                    let attr = attr.map_err(|_| INVALID)?;
                    if i >= 256 {
                        return Err(INVALID);
                    }
                    let local = attr.key.local_name();
                    let key = local.as_ref();
                    let value = attr
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map_err(|_| INVALID)?;
                    if key.starts_with("on")
                        || key == "href"
                            && !value.starts_with('#')
                            && !value.starts_with("data:image/png;base64,")
                            && !value.starts_with("data:image/jpeg;base64,")
                    {
                        audit.issue("FAIL", "SVG 有外部引用或事件属性，未加载引用。");
                    }
                    if depth == 0 {
                        match key {
                            "width" => dims[0] = inches(&value)?,
                            "height" => dims[1] = inches(&value)?,
                            "viewBox" => {
                                let numbers = value
                                    .split(|c: char| c == ',' || c.is_whitespace())
                                    .filter(|s| !s.is_empty())
                                    .take(5)
                                    .map(str::parse::<f64>)
                                    .collect::<std::result::Result<Vec<_>, _>>()
                                    .map_err(|_| INVALID)?;
                                if numbers.len() != 4
                                    || numbers.iter().any(|x| !x.is_finite())
                                    || numbers[2] <= 0.
                                    || numbers[3] <= 0.
                                {
                                    return Err(INVALID);
                                }
                                out["view_box"] = json!(numbers);
                            }
                            _ => (),
                        }
                    }
                }
                if open {
                    depth += 1;
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or(INVALID)?,
            Event::Decl(_) | Event::DocType(_) if root => return Err(INVALID),
            Event::PI(_) => audit.issue("FAIL", "SVG 含处理指令，未执行。"),
            Event::Comment(_) | Event::Decl(_) | Event::DocType(_) => (),
            Event::Eof => break,
            _ if depth == 0 => return Err(INVALID),
            _ => (),
        }
    }
    if !root || depth != 0 {
        return Err(INVALID);
    }
    if drawings == 0 {
        audit.issue("FAIL", "未检测到可绘制的 SVG 图元。");
    }
    if let [Some(w), Some(h)] = dims {
        out["size_inches"] = json!([w, h]);
    } else {
        audit.issue("WARN", "SVG 未指定绝对宽高，请核对出版尺寸。");
    }
    out["embedded_images"] = json!(raster_count);
    out["text_nodes"] = json!(text_count);
    out["inspection"] = json!("svg_structure");
    Ok(())
}

fn pdf(data: &[u8], out: &mut Value, audit: &mut Audit) -> Result<()> {
    use pdf_extract::{Dictionary, Document, Object};
    if !data.starts_with(b"%PDF-") || !data.trim_ascii_end().ends_with(b"%%EOF") {
        return Err(INVALID);
    }
    let doc = Document::load_mem(data).map_err(|_| INVALID)?;
    if doc.is_encrypted() || doc.was_encrypted() || doc.objects.len() > 30_000 {
        return Err(INVALID);
    }
    let pages = crate::pdf::pages(&doc, 128).ok_or(INVALID)?;
    let mut fonts = 0;
    let mut unembedded = 0;
    let mut type3 = 0;
    let check = |font: &Dictionary| {
        let descriptor = font
            .get(b"FontDescriptor")
            .ok()
            .and_then(|o| doc.dereference(o).ok())
            .and_then(|(_, o)| o.as_dict().ok());
        descriptor.is_some_and(|d| {
            ["FontFile", "FontFile2", "FontFile3"].iter().any(|k| {
                d.get(k.as_bytes())
                    .ok()
                    .and_then(|o| doc.dereference(o).ok())
                    .and_then(|(_, o)| o.as_stream().ok())
                    .is_some_and(|s| !s.content.is_empty())
            })
        })
    };
    for page in &pages {
        let Some(resources) = page.resources.filter(|r| r.has(b"Font")) else {
            continue;
        };
        let page_fonts = resources
            .get_deref(b"Font", &doc)
            .and_then(Object::as_dict)
            .map_err(|_| INVALID)?;
        for (_, value) in page_fonts {
            let font = doc
                .dereference(value)
                .and_then(|(_, v)| v.as_dict())
                .map_err(|_| INVALID)?;
            fonts += 1;
            if fonts > 4096 {
                return Err(INVALID);
            }
            let subtype = font
                .get(b"Subtype")
                .and_then(Object::as_name)
                .map_err(|_| INVALID)?;
            if subtype == b"Type3" {
                type3 += 1;
                continue;
            }
            let embedded = if subtype == b"Type0" {
                let entries = font
                    .get(b"DescendantFonts")
                    .and_then(|o| doc.dereference(o))
                    .and_then(|(_, o)| o.as_array())
                    .map_err(|_| INVALID)?;
                !entries.is_empty()
                    && entries.iter().all(|o| {
                        doc.dereference(o)
                            .ok()
                            .and_then(|(_, o)| o.as_dict().ok())
                            .is_some_and(check)
                    })
            } else {
                check(font)
            };
            if !embedded {
                unembedded += 1;
            }
        }
    }
    if type3 > 0 {
        audit.issue("FAIL", "PDF 包含 Type 3 字体，请重新嵌入可接受的字体。");
    }
    if unembedded > 0 {
        audit.issue("WARN", "PDF 部分字体未嵌入，请核对跨设备显示。");
    }
    if fonts == 0 {
        audit.issue("WARN", "未找到页面字体资源，文字可能已转为轮廓或位图。");
    }
    out["pages"] = json!(pages.len());
    out["fonts"] = json!({"checked":fonts,"type3":type3,"unembedded":unembedded});
    out["inspection"] = json!("pdf_page_fonts");
    Ok(())
}

fn eps(data: &[u8], out: &mut Value, audit: &mut Audit) -> Result<()> {
    let contents = String::from_utf8_lossy(data);
    if !contents
        .lines()
        .next()
        .is_some_and(|line| line.starts_with("%!PS-Adobe-") && line.contains("EPSF-"))
    {
        return Err(INVALID);
    }
    let bbox = contents
        .lines()
        .filter_map(|s| s.strip_prefix("%%BoundingBox:"))
        .find(|v| v.trim() != "(atend)")
        .ok_or(INVALID)?;
    let coords = bbox
        .split_whitespace()
        .take(5)
        .map(str::parse::<f64>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| INVALID)?;
    if coords.len() != 4
        || coords.iter().any(|v| !v.is_finite() || v.abs() > 1e8)
        || coords[2] <= coords[0]
        || coords[3] <= coords[1]
    {
        return Err(INVALID);
    }
    out["size_inches"] = json!([(coords[2] - coords[0]) / 72., (coords[3] - coords[1]) / 72.]);
    out["inspection"] = json!("eps_bounding_box");
    audit.issue(
        "WARN",
        "只读取了 EPS 文件头和边界，未执行 PostScript，请另行复核画面和字体。",
    );
    Ok(())
}
