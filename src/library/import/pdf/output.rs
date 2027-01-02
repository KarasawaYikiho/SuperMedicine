//! One page-tree enumeration for extraction. Keep a fresh layout tracker per
//! page so the previous page's coordinates never change leading whitespace.
use super::super::TextLimit;
use super::{Document, ImportRequest, Page, check_content};
use pdf_extract::{MediaBox, OutputDev, OutputError, PlainTextOutput, Transform};
use std::{cell::Cell, io, slice};

pub(in crate::library::import) fn extract_pages(
    doc: &Document,
    checked: &[Page<'_>],
    request: ImportRequest<'_>,
    budget: usize,
) -> Option<Vec<String>> {
    let remaining = Cell::new(budget);
    let mut buffers: Vec<_> = checked
        .iter()
        .map(|_| TextLimit {
            bytes: Vec::new(),
            remaining: &remaining,
            request,
        })
        .collect();
    let mut output = Pages {
        doc,
        checked,
        pending: buffers.iter_mut(),
        current: None,
    };
    pdf_extract::output_doc(doc, &mut output).ok()?;
    // Never publish a prefix or manufacture a missing blank page.
    if output.pending.len() != 0 || output.current.is_some() || !request.active() {
        return None;
    }
    buffers
        .into_iter()
        .map(|w| String::from_utf8(w.bytes).ok())
        .collect()
}

struct Pages<'a, 'r> {
    doc: &'a Document,
    checked: &'a [Page<'a>],
    pending: slice::IterMut<'a, TextLimit<'r>>,
    current: Option<PlainTextOutput<&'a mut dyn io::Write>>,
}

fn invalid() -> OutputError {
    io::Error::other("PDF page output interrupted").into()
}

impl<'a> Pages<'a, '_> {
    fn page(&mut self) -> Result<&mut PlainTextOutput<&'a mut dyn io::Write>, OutputError> {
        self.current.as_mut().ok_or_else(invalid)
    }
}

impl OutputDev for Pages<'_, '_> {
    fn begin_page(
        &mut self,
        n: u32,
        media_box: &MediaBox,
        art_box: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), OutputError> {
        let index = self.checked.len() - self.pending.len();
        if n as usize != index + 1 || self.current.is_some() {
            return Err(invalid());
        }
        let buffer = self.pending.next().ok_or_else(invalid)?;
        let request = buffer.request;
        // This callback runs before the backend interprets the page stream.
        if !request.active()
            || check_content(self.doc, &self.checked[index], request).is_none()
            || !request.active()
        {
            return Err(invalid());
        }
        self.current
            .insert(PlainTextOutput::new(buffer))
            .begin_page(n, media_box, art_box)
    }
    fn end_page(&mut self) -> Result<(), OutputError> {
        self.current.take().ok_or_else(invalid)?.end_page()
    }
    fn output_character(
        &mut self,
        trm: &Transform,
        width: f64,
        spacing: f64,
        size: f64,
        text: &str,
    ) -> Result<(), OutputError> {
        self.page()?
            .output_character(trm, width, spacing, size, text)
    }
    fn begin_word(&mut self) -> Result<(), OutputError> {
        self.page()?.begin_word()
    }
    fn end_word(&mut self) -> Result<(), OutputError> {
        self.page()?.end_word()
    }
    fn end_line(&mut self) -> Result<(), OutputError> {
        self.page()?.end_line()
    }
}
