//! A single read-only page image, never text evidence or a new index.
#[cfg(test)]
mod fixture;
mod process;
mod protocol;
#[cfg(test)]
mod tests;
mod worker;

use super::{App, Error, Library, LibraryError, Result};
use protocol::{BUNDLED_FONT, INTERPRETER_WARNING, Preview, Request};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
pub use worker::worker_entry;

const WORKER_ARG: &str = "--internal-pdf-page-v1";
const DEADLINE: Duration = Duration::from_secs(10);

pub struct PdfPreview {
    pub png: Vec<u8>,
    /// Includes standard 14 substitutes. This alone is not a rendering error.
    pub bundled_font: bool,
    /// The renderer reported a font, image or annotation problem.
    pub incomplete: bool,
}

struct Target {
    ws: String,
    id: String,
    imported_at: String,
    page: u32,
    edge: u32,
}

impl Target {
    fn run(
        self,
        library: Library,
        owner: Weak<()>,
        end: Instant,
        render: impl FnOnce(Request, &[u8], &dyn Fn() -> Result<()>) -> Result<Preview>,
    ) -> Result<PdfPreview> {
        let active = || {
            if owner.strong_count() == 0 {
                Err(Error::PdfPreview)
            } else if Instant::now() >= end {
                Err(Error::PdfPreviewTimeout)
            } else {
                Ok(())
            }
        };
        active()?;
        let source =
            library.preview_source(&self.ws, &self.id, &self.imported_at, self.page, || {
                active().is_ok()
            })?;
        active()?;
        let (pages, bytes) = source.ok_or(Error::PdfPreview)?;
        let request = Request {
            page: self.page,
            pages,
            edge: self.edge,
        };
        if !request.valid(bytes.len()) {
            return Err(Error::PdfPreview);
        }
        active()?;
        let preview = render(request, &bytes, &active)?;
        drop(bytes);
        active()?;
        // No transaction spans the render. Reject a removed or reimported
        // document, a rebuilt index or a recreated workspace.
        let latest = library.preview_paper(&self.ws, &self.id, || active().is_ok())?;
        active()?;
        let latest = latest.ok_or(Error::PdfPreview)?;
        if latest.imported_at != self.imported_at
            || latest.format != ".pdf"
            || latest.pages != pages
        {
            return Err(LibraryError::StalePaper.into());
        }
        active()?;
        Ok(PdfPreview {
            png: preview.png,
            bundled_font: preview.warnings & BUNDLED_FONT != 0,
            incomplete: preview.warnings & INTERPRETER_WARNING != 0,
        })
    }
}

impl App {
    /// Use the workspace-bound Library supplied by the current request.
    /// The HTTP future alone keeps the render alive. Both execution permits
    /// remain with the blocking closure until its process and pipes are gone.
    pub async fn pdf_preview(
        &self,
        library: Library,
        ws: String,
        id: String,
        imported_at: String,
        page: u32,
        edge: u32,
    ) -> Result<PdfPreview> {
        let end = Instant::now() + DEADLINE;
        if !(1..=2048).contains(&edge) {
            return Err(Error::Invalid("预览长边须为 1 至 2048 像素。"));
        }
        let target = Target {
            ws,
            id,
            imported_at,
            page,
            edge,
        };
        self.preview_until(library, target, end).await
    }

    async fn preview_until(
        &self,
        library: Library,
        target: Target,
        end: Instant,
    ) -> Result<PdfPreview> {
        let permit = self
            .preview_jobs
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::Busy)?;
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        let work = self.blocking(move || {
            let _permit = permit;
            target.run(library, request, end, |r, bytes, active| {
                process::spawn(r, bytes, active)
            })
        });
        // Bound the response even when the blocking pool is saturated or
        // SQLite is in a non-interruptible operation. The job owns cleanup.
        let result = tokio::time::timeout_at(end.into(), work).await;
        drop(owner);
        result.map_err(|_| Error::PdfPreviewTimeout)?
    }
}
