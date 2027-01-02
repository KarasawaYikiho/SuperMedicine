use super::{Audit, INVALID, Result};
type Metadata = ([u32; 2], Option<[f64; 2]>);

pub(super) fn inspect(ext: &str, bytes: &[u8], audit: &mut Audit) -> Result<Metadata> {
    match ext {
        "png" => png_info(bytes),
        "jpg" | "jpeg" => {
            audit.issue(
                "FAIL",
                "JPEG 为有损格式，线条和文字可能失真。请使用原始数据导出矢量图或无损图。",
            );
            jpeg(bytes)
        }
        "tif" | "tiff" => {
            audit.issue(
                "WARN",
                "仅检查 TIFF 首帧的尺寸、分辨率及数据区范围，未解码所有像素。",
            );
            tiff(bytes)
        }
        _ => Err(INVALID),
    }
}

fn png_info(bytes: &[u8]) -> Result<Metadata> {
    if !bytes.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82") {
        return Err(INVALID);
    }
    let mut dec = png::Decoder::new_with_limits(
        std::io::Cursor::new(bytes),
        png::Limits {
            bytes: 16 * 1024 * 1024,
        },
    );
    dec.set_ignore_text_chunk(true);
    dec.set_ignore_iccp_chunk(true);
    let mut reader = dec.read_info().map_err(|_| INVALID)?;
    let info = reader.info();
    if info.animation_control.is_some()
        || u64::from(info.width) * u64::from(info.height) > 16_000_000
        || info.width > 32768
        || info.height > 32768
    {
        return Err(INVALID);
    }
    let size = [info.width, info.height];
    let dpi = info
        .pixel_dims
        .filter(|p| p.unit == png::Unit::Meter)
        .map(|p| [f64::from(p.xppu) * 0.0254, f64::from(p.yppu) * 0.0254]);
    while reader.next_row().map_err(|_| INVALID)?.is_some() {}
    reader.finish().map_err(|_| INVALID)?;
    Ok((size, dpi))
}

// JPEG already fails the lossless line-art criterion. Only inspect JFIF
// resolution and frame geometry. Never dispatch it to an image renderer.
fn jpeg(bytes: &[u8]) -> Result<Metadata> {
    let mut data = bytes
        .strip_prefix(b"\xff\xd8")
        .and_then(|s| s.strip_suffix(b"\xff\xd9"))
        .ok_or(INVALID)?;
    let mut dpi = None;
    let mut size = None;
    while data.len() >= 4 && data[0] == 255 {
        let marker = data[1];
        if marker == 255 {
            data = &data[1..];
            continue;
        }
        let len = u16::from_be_bytes([data[2], data[3]]) as usize;
        let block = data.get(4..len + 2).ok_or(INVALID)?;
        if marker == 0xe0 && block.starts_with(b"JFIF\0") && block.len() >= 12 {
            let factor = match block[7] {
                1 => 1.,
                2 => 2.54,
                _ => 0.,
            };
            if factor > 0. {
                dpi = Some([
                    f64::from(u16::from_be_bytes([block[8], block[9]])) * factor,
                    f64::from(u16::from_be_bytes([block[10], block[11]])) * factor,
                ]);
            }
        }
        if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) && block.len() >= 6 {
            size = Some([
                u32::from(u16::from_be_bytes([block[3], block[4]])),
                u32::from(u16::from_be_bytes([block[1], block[2]])),
            ]);
        }
        data = &data[len + 2..];
        if marker == 0xda && !data.is_empty() {
            return Ok((size.ok_or(INVALID)?, dpi));
        }
    }
    Err(INVALID)
}

fn tiff(bytes: &[u8]) -> Result<Metadata> {
    let little = match bytes.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return Err(INVALID),
    };
    let read = |offset: usize, len: usize| -> Result<u32> {
        let slice = bytes
            .get(offset..offset.checked_add(len).ok_or(INVALID)?)
            .ok_or(INVALID)?;
        let mut n = 0;
        for i in 0..len {
            n = (n << 8) | u32::from(slice[if little { len - i - 1 } else { i }]);
        }
        Ok(n)
    };
    let bounded = |n: u32| -> Result<usize> {
        let i = n as usize;
        if i >= bytes.len() {
            Err(INVALID)
        } else {
            Ok(i)
        }
    };
    let dir = bounded(read(4, 4)?)?;
    let count = read(dir, 2)? as usize;
    if dir < 8 || count > 512 || dir + 6 + 12 * count > bytes.len() {
        return Err(INVALID);
    }
    let mut size = [0; 2];
    let mut resolution = [None; 2];
    let mut unit = 2;
    let mut offsets = Vec::new();
    let mut lengths = Vec::new();
    let mut tags = std::collections::BTreeSet::new();
    for i in 0..count {
        let p = dir + 2 + 12 * i;
        let tag = read(p, 2)?;
        if !tags.insert(tag) {
            return Err(INVALID);
        }
        if !matches!(tag, 256 | 257 | 273 | 279 | 282 | 283 | 296 | 324 | 325) {
            continue;
        }
        let kind = read(p + 2, 2)?;
        let n = read(p + 4, 4)? as usize;
        if !(1..=32768).contains(&n) {
            return Err(INVALID);
        }
        if tag == 282 || tag == 283 {
            if kind != 5 || n != 1 {
                return Err(INVALID);
            }
            let at = bounded(read(p + 8, 4)?)?;
            resolution[(tag - 282) as usize] =
                Some(f64::from(read(at, 4)?) / f64::from(read(at + 4, 4)?));
            continue;
        }
        let len = match kind {
            3 => 2,
            4 => 4,
            _ => return Err(INVALID),
        };
        let at = if len * n <= 4 {
            p + 8
        } else {
            bounded(read(p + 8, 4)?)?
        };
        match tag {
            256 | 257 if n == 1 => size[(tag - 256) as usize] = read(at, len)?,
            296 if n == 1 => unit = read(at, len)?,
            273 | 279 | 324 | 325 => {
                let target = if matches!(tag, 273 | 324) {
                    &mut offsets
                } else {
                    &mut lengths
                };
                if !target.is_empty() {
                    return Err(INVALID);
                }
                for k in 0..n {
                    target.push(read(at + k * len, len)?)
                }
            }
            _ => return Err(INVALID),
        }
    }
    if offsets.is_empty()
        || offsets.len() != lengths.len()
        || offsets
            .iter()
            .zip(lengths)
            .any(|(&p, l)| p < 8 || l == 0 || u64::from(p) + u64::from(l) > bytes.len() as u64)
    {
        return Err(INVALID);
    }
    let dpi = match (unit, resolution) {
        (2 | 3, [Some(x), Some(y)]) => {
            let multiplier = if unit == 3 { 2.54 } else { 1. };
            Some([x * multiplier, y * multiplier])
        }
        _ => None,
    };
    Ok((size, dpi))
}
