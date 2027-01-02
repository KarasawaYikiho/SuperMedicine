//! GFM expects escaped pipes even inside code spans and discards extra cells.
//! Keep literal code and leave a mismatched row as ordinary, visible Markdown.
use super::sections::Fence;
use std::borrow::Cow;

fn row(line: &str) -> (usize, Cow<'_, str>) {
    let raw = line.trim();
    let bytes = raw.as_bytes();
    let mut result = String::new();
    let (mut offset, mut index, mut ticks, mut columns) = (0, 0, 0, 1usize);
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if matches!(bytes.get(index + 1), Some(b'|' | b'\\' | b'`')) => index += 2,
            b'`' => {
                let start = index;
                while bytes.get(index) == Some(&b'`') {
                    index += 1;
                }
                let n = index - start;
                if ticks == 0 {
                    ticks = n;
                } else if ticks == n {
                    ticks = 0;
                }
            }
            b'|' => {
                if ticks > 0 {
                    result.push_str(&raw[offset..index]);
                    result.push('\\');
                    offset = index;
                } else if index > 0 && index + 1 < bytes.len() {
                    columns += 1;
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    if result.is_empty() {
        return (columns, Cow::Borrowed(line));
    }
    result.push_str(&raw[offset..]);
    (columns, Cow::Owned(result))
}

fn divider(line: &str) -> Option<usize> {
    let line = line.trim();
    if !line.contains('|') || !line.contains('-') {
        return None;
    }
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    let mut n = 0;
    for cell in line.split('|') {
        let cell = cell.trim();
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        if cell.is_empty() || !cell.bytes().all(|b| b == b'-') {
            return None;
        }
        n += 1;
    }
    Some(n)
}

pub(super) fn prepare(text: &str) -> Cow<'_, str> {
    if !text.contains('|') || !text.contains('-') {
        return Cow::Borrowed(text);
    }
    let mut lines = text.split_inclusive('\n').peekable();
    let mut output = String::new();
    let mut offset = 0;
    let mut last = 0;
    let mut table = None;
    let mut fence = Fence::default();
    while let Some(line) = lines.next() {
        let blocked = fence.contains(line) || line.starts_with("    ") || line.starts_with('\t');
        let mut replacement = None;
        if let Some(n) = table {
            let (cols, fixed) = row(line);
            let short = line.trim_start();
            if blocked || !line.contains('|') || cols != n || short.starts_with(['>', '#']) {
                if !short.is_empty() {
                    output.push_str(&text[last..offset]);
                    output.push('\n');
                    last = offset;
                }
                table = None;
            } else {
                replacement = Some(fixed);
            }
        }
        if table.is_none()
            && !blocked
            && line.contains('|')
            && let Some(cols) = lines.peek().and_then(|l| divider(l))
        {
            let (count, fixed) = row(line);
            if cols == count {
                table = Some(cols);
                replacement = Some(fixed);
            }
        }
        if let Some(Cow::Owned(fixed)) = replacement {
            output.push_str(&text[last..offset]);
            output.push_str(&fixed);
            if line.ends_with('\n') {
                output.push('\n');
            }
            last = offset + line.len();
        }
        offset += line.len();
    }
    if output.is_empty() {
        Cow::Borrowed(text)
    } else {
        output.push_str(&text[last..]);
        Cow::Owned(output)
    }
}
