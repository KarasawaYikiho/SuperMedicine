//! Check operations before emitting any text. The backend otherwise accepts
//! a valid prefix of a broken content stream and interprets image bytes as PDF.
use pdf_extract::{Dictionary, Document, Object, Stream, content::Content};

use super::{ImportRequest, MAX_FILE_BYTES};
use crate::pdf::Page;

/// Only mutate the transient extraction copy, never the original archive.
/// Text in a scan's OCR layer lives in the page stream, not the pixel data.
pub(super) fn omit_image_data(doc: &mut Document) {
    for obj in doc.objects.values_mut() {
        if let Object::Stream(stream) = obj
            && stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image")
        {
            stream.set_plain_content(Vec::new());
        }
    }
}

pub(super) fn check_content(
    doc: &Document,
    page: &Page<'_>,
    request: ImportRequest<'_>,
) -> Option<()> {
    let mut remaining = MAX_FILE_BYTES;
    // get_page_content falls back to the wire bytes when a filter fails.
    // A corrupt or unsupported stream must not become searchable text.
    let mut data = Vec::new();
    for id in doc.get_page_contents(page.id) {
        request.check().ok()?;
        let stream = doc.get_object(id).ok()?.as_stream().ok()?;
        let part = decoded(stream)?;
        request.check().ok()?;
        if part.len() >= remaining.checked_sub(data.len())? {
            return None;
        }
        data.extend_from_slice(&part);
        data.push(b'\n');
    }
    validate(doc, &data, page.resources, &mut remaining, 0, request)
}

fn decoded(stream: &Stream) -> Option<Vec<u8>> {
    if stream.dict.has(b"Filter") {
        stream.filters().ok()?;
    }
    stream.get_plain_content().ok()
}

// Count every invocation: the same form may be drawn more than once. This
// limits decoded operations, independently of the UTF-8 output budget. The
// parser may already have allocated a stream before returning its bytes.
fn validate(
    doc: &Document,
    data: &[u8],
    resources: Option<&Dictionary>,
    remaining: &mut usize,
    depth: usize,
    request: ImportRequest<'_>,
) -> Option<()> {
    request.check().ok()?;
    *remaining = remaining.checked_sub(data.len())?;
    for op in Content::decode_strict(data).ok()?.operations {
        request.check().ok()?;
        let kind = match op.operator.as_str() {
            "Do" => b"XObject".as_slice(),
            "Tf" => b"Font".as_slice(),
            _ => continue,
        };
        let name = op.operands.first()?.as_name().ok()?;
        let resource = resources?
            .get_deref(kind, doc)
            .ok()?
            .as_dict()
            .ok()?
            .get_deref(name, doc)
            .ok()?;
        if kind == b"Font" {
            resource.as_dict().ok()?;
            continue;
        }
        let stream = resource.as_stream().ok()?;
        match stream
            .dict
            .get_deref(b"Subtype", doc)
            .ok()?
            .as_name()
            .ok()?
        {
            b"Image" => {}
            b"Form" if depth < 16 => {
                let local = if stream.dict.has(b"Resources") {
                    Some(
                        stream
                            .dict
                            .get_deref(b"Resources", doc)
                            .ok()?
                            .as_dict()
                            .ok()?,
                    )
                } else {
                    resources
                };
                let nested = decoded(stream)?;
                validate(doc, &nested, local, remaining, depth + 1, request)?;
            }
            _ => return None,
        }
    }
    Some(())
}
