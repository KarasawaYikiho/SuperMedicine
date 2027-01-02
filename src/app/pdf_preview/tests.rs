use super::fixture::fixture;
use super::protocol::{MAX_PIXELS, MAX_PNG};
use super::*;
use std::io::Cursor;

fn request(page: u32, edge: u32) -> Request {
    Request {
        page,
        pages: 3,
        edge,
    }
}

fn preview(r: Request, bytes: &[u8]) -> Option<Preview> {
    worker::render(r, bytes.to_owned())
}

struct Image(u32, u32, Vec<u8>);
impl Image {
    fn decode(preview: &Preview) -> Self {
        let mut reader = png::Decoder::new(Cursor::new(&preview.png))
            .read_info()
            .unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut data).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        assert!(info.width * info.height <= MAX_PIXELS);
        Self(info.width, info.height, data)
    }

    fn pixel(&self, x: u32, y: u32) -> &[u8] {
        let offset = ((self.0 * y + x) * 4) as usize;
        &self.2[offset..offset + 4]
    }
}

#[test]
fn chart_text_and_original_raster_keep_position() {
    let pdf = fixture("Helvetica");
    let preview = preview(request(1, 800), &pdf).unwrap();
    assert_eq!(preview.warnings, BUNDLED_FONT);
    let image = Image::decode(&preview);
    assert_eq!((image.0, image.1), (800, 600));
    assert_eq!(image.pixel(1, 1), [255; 4]);
    assert!(image.pixel(150, 420)[2] > 160);
    assert!(image.pixel(270, 340)[1] > 120);
    assert!(image.pixel(390, 200)[0] > 200);
    assert_eq!(image.pixel(150, 340), [255; 4]);
    for (x, y, expected) in [
        (600, 160, [255, 0, 0, 255]),
        (680, 160, [0, 255, 0, 255]),
        (600, 240, [0, 0, 255, 255]),
        (680, 240, [255, 255, 0, 255]),
    ] {
        assert_eq!(image.pixel(x, y), expected);
    }
    let ink = image.2[(40 * 800 * 4)..(90 * 800 * 4)]
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] < 100)
        .count();
    assert!(ink > 500, "{ink}");
}

#[test]
fn rotation_and_crop_select_only_requested_page() {
    let p = preview(request(2, 600), &fixture("Helvetica")).unwrap();
    assert_eq!(p.warnings, 0);
    let image = Image::decode(&p);
    assert_eq!((image.0, image.1), (400, 600));
    assert_eq!(image.pixel(100, 100), [0, 0, 255, 255]);
    assert_eq!(image.pixel(200, 300), [255; 4]);
    assert!(!image.2.as_chunks::<4>().0.contains(&[255, 0, 0, 255]));
}

#[test]
fn square_blank_page_respects_area_limit() {
    let image = Image::decode(&preview(request(3, 2048), &fixture("Helvetica")).unwrap());
    assert_eq!((image.0, image.1), (1414, 1414));
    assert!(image.2.iter().all(|&n| n == 255));
}

#[test]
fn reports_substituted_fonts() {
    let result = preview(request(1, 400), &fixture("SyntheticUnembeddedFace")).unwrap();
    assert_ne!(result.warnings & BUNDLED_FONT, 0);
}

#[test]
fn protocol_rejects_truncated_trailing_and_oversize_bytes() {
    let req = request(1, 800);
    let mut wire = Vec::new();
    req.send(&mut wire, b"test").unwrap();
    assert!(!req.valid(crate::library::MAX_FILE_BYTES + 1));
    assert!(Request::read(&wire[..wire.len() - 1]).is_err());
    wire.push(0);
    assert!(Request::read(&wire[..]).is_err());
    wire[16..20].copy_from_slice(&((crate::library::MAX_FILE_BYTES + 1) as u32).to_be_bytes());
    assert!(Request::read(&wire[..]).is_err());
    wire[0] = 0;
    assert!(Request::read(&wire[..]).is_err());
    let p = preview(request(1, 400), &fixture("Helvetica")).unwrap();
    wire.clear();
    p.send(&mut wire).unwrap();
    assert!(Preview::read(&wire[..wire.len() - 1], req).is_err());
    assert!(Preview::read(&wire[..], request(1, 300)).is_err());
    wire.push(0);
    assert!(Preview::read(&wire[..], req).is_err());
    wire[8..12].copy_from_slice(&((MAX_PNG + 1) as u32).to_be_bytes());
    assert!(Preview::read(&wire[..], req).is_err());
}

fn target(paper: &crate::library::Paper) -> Target {
    Target {
        ws: "a".into(),
        id: paper.id.clone(),
        imported_at: paper.imported_at.clone(),
        page: 1,
        edge: 400,
    }
}

fn library() -> (tempfile::TempDir, Library, crate::library::Paper) {
    let root = tempfile::tempdir().unwrap();
    let library = Library::open(root.path()).unwrap();
    let ws = library.create_workspace("a", None).unwrap();
    let library = library.for_workspace("a", &ws.instance_id);
    let paper = library
        .import_bytes("a", "sample.pdf", &fixture("Helvetica"))
        .unwrap()
        .paper;
    assert_eq!(paper.pages, 3);
    (root, library, paper)
}

#[test]
fn render_keeps_original_and_text_index_intact() {
    let (_root, library, paper) = library();
    let owner = Arc::new(());
    let text = library.page("a", &paper.id, 1).unwrap();
    let result = target(&paper)
        .run(
            library.clone(),
            Arc::downgrade(&owner),
            Instant::now() + DEADLINE,
            |r, bytes, active| {
                active()?;
                assert_eq!(bytes, fixture("Helvetica"));
                preview(r, bytes).ok_or(Error::PdfPreview)
            },
        )
        .unwrap();
    assert!(result.bundled_font && !result.incomplete);
    assert!(result.png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(
        library.original("a", &paper.id).unwrap(),
        fixture("Helvetica")
    );
    assert_eq!(library.page("a", &paper.id, 1).unwrap(), text);
    assert!(!library.search("a", "Synthetic", 1).unwrap().is_empty());
}

#[test]
fn reimport_while_rendering_discards_the_old_page() {
    let (_root, library, paper) = library();
    let owner = Arc::new(());
    let outcome = target(&paper).run(
        library.clone(),
        Arc::downgrade(&owner),
        Instant::now() + DEADLINE,
        |r, bytes, _| {
            library.delete_paper("a", &paper.id, &paper.id)?;
            let next = library.import_bytes("a", "next.pdf", bytes)?.paper;
            assert_ne!(paper.imported_at, next.imported_at);
            preview(r, bytes).ok_or(Error::PdfPreview)
        },
    );
    assert!(matches!(
        outcome,
        Err(Error::Library(LibraryError::StalePaper))
    ));
}

#[test]
fn invalid_scope_or_archive_rejected_before_rendering() {
    let (_root, library, paper) = library();
    let owner = Arc::new(());
    let run = |target: Target, requested: Weak<()>, end| {
        target.run(library.clone(), requested, end, |_, _, _| {
            panic!("must not render")
        })
    };
    let end = Instant::now() + DEADLINE;
    let alive = Arc::downgrade(&owner);
    let early = |target| run(target, alive.clone(), end);
    assert!(matches!(
        run(target(&paper), Weak::new(), end),
        Err(Error::PdfPreview)
    ));
    assert!(matches!(
        run(target(&paper), alive.clone(), Instant::now()),
        Err(Error::PdfPreviewTimeout)
    ));
    for page in [0, 4] {
        assert!(matches!(
            early(Target {
                page,
                ..target(&paper)
            }),
            Err(Error::Library(LibraryError::PageNotFound))
        ));
    }
    let txt = library
        .import_bytes("a", "other.txt", b"data")
        .unwrap()
        .paper;
    assert!(matches!(
        early(target(&txt)),
        Err(Error::Library(LibraryError::PageNotFound))
    ));
    assert!(matches!(
        early(Target {
            imported_at: "old".into(),
            ..target(&paper)
        }),
        Err(Error::Library(LibraryError::StalePaper))
    ));
    library
        .transaction(Some("a"), true, |db| {
            db.execute(
                "UPDATE originals SET content=x'01' WHERE paper=?1",
                [&paper.id],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        early(target(&paper)),
        Err(Error::Library(LibraryError::Integrity))
    ));
    library.delete_workspace("a", "a").unwrap();
    assert!(matches!(
        early(target(&paper)),
        Err(Error::Library(LibraryError::StaleWorkspace))
    ));
}

#[test]
fn worker_rejects_malformed_and_disagreeing_documents() {
    let pdf = fixture("Helvetica");
    assert!(preview(request(1, 400), b"not a document").is_none());
    assert!(
        preview(
            Request {
                pages: 2,
                ..request(1, 400)
            },
            &pdf
        )
        .is_none()
    );
    for (page, edge) in [(0, 1), (4, 1), (1, 0), (1, 2049)] {
        assert!(!request(page, edge).valid(pdf.len()));
    }
}

#[test]
fn supervisor_reaps_startup_cancellation_and_timeout() {
    for cancelled in [true, false] {
        let first = std::cell::Cell::new(true);
        let outcome = process::spawn(request(1, 400), &fixture("Helvetica"), || {
            if first.replace(false) {
                return Ok(());
            }
            if cancelled {
                Err(Error::PdfPreview)
            } else {
                Err(Error::PdfPreviewTimeout)
            }
        });
        assert!(matches!(outcome, Err(Error::PdfPreview)) == cancelled);
        assert!(matches!(outcome, Err(Error::PdfPreviewTimeout)) != cancelled);
    }
}

#[tokio::test]
async fn app_requires_bound_workspace_and_releases_both_permits_on_error() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let ws = app.library.create_workspace("a", None).unwrap();
    let library = app.library.for_workspace("a", &ws.instance_id);
    let paper = library
        .import_bytes("a", "sample.pdf", &fixture("Helvetica"))
        .unwrap()
        .paper;
    let submit = |library, page, edge| {
        app.pdf_preview(
            library,
            "a".into(),
            paper.id.clone(),
            paper.imported_at.clone(),
            page,
            edge,
        )
    };
    assert!(matches!(
        submit(app.library.clone(), 1, 400).await,
        Err(Error::Library(LibraryError::StaleWorkspace))
    ));
    let held = app.preview_jobs.try_acquire().unwrap();
    assert!(matches!(
        submit(library.clone(), 1, 400).await,
        Err(Error::Busy)
    ));
    drop(held);
    let all = app.jobs.try_acquire_many(4).unwrap();
    assert!(matches!(
        submit(library.clone(), 1, 400).await,
        Err(Error::Busy)
    ));
    drop(all);
    assert!(matches!(
        submit(library.clone(), 0, 400).await,
        Err(Error::Library(LibraryError::PageNotFound))
    ));
    assert!(matches!(
        submit(library, 1, 2049).await,
        Err(Error::Invalid(_))
    ));
    assert_eq!(app.jobs.available_permits(), 4);
    assert_eq!(app.preview_jobs.available_permits(), 1);
}

#[test]
fn scan_without_ocr_is_renderable_without_becoming_text() {
    use pdf_extract::{Document, Object, Stream, dictionary};
    let mut doc = Document::load_mem(&fixture("Helvetica")).unwrap();
    let mut pixels = vec![255_u8; 1200 * 900];
    pixels[..1200 * 450].fill(0);
    let image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 1200, "Height" => 900,
            "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray",
        },
        pixels,
    );
    let ops = Stream::new(dictionary! {}, b"q 400 0 0 300 0 0 cm /Im Do Q".to_vec());
    doc.objects.insert((7, 0), Object::Stream(image));
    doc.objects.insert((8, 0), Object::Stream(ops));
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    let (_root, library, _) = library();
    let paper = library.import_bytes("a", "scan.pdf", &bytes).unwrap().paper;
    assert_eq!(paper.status, "ocr_required");
    let (pages, data) = library
        .preview_source("a", &paper.id, &paper.imported_at, 1, || true)
        .unwrap()
        .unwrap();
    assert_eq!(pages, 3);
    let result = worker::render(request(1, 800), data).unwrap();
    let image = Image::decode(&result);
    assert_eq!(image.pixel(400, 100), [0, 0, 0, 255]);
    assert_eq!(image.pixel(400, 500), [255; 4]);
    assert_eq!(
        library.paper("a", &paper.id).unwrap().status,
        "ocr_required"
    );
    // The original spans five digest blocks. Cancel during verification.
    let calls = std::cell::Cell::new(0);
    let stopped = library
        .preview_source("a", &paper.id, &paper.imported_at, 1, || {
            calls.set(calls.get() + 1);
            calls.get() < 5
        })
        .unwrap();
    assert!(stopped.is_none());
}

async fn settled(app: &App) {
    tokio::time::timeout(Duration::from_secs(2), async {
        let _preview = app.preview_jobs.acquire().await.unwrap();
        let _jobs = app.jobs.acquire_many(4).await.unwrap();
    })
    .await
    .expect("blocking and preview slots must be returned");
}

#[tokio::test]
async fn deadline_and_disconnect_stop_waiting_for_the_database() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let (_data, library, paper) = library();
    let held = library.clone();
    let (ready, started) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        held.transaction(Some("a"), false, |_| {
            ready.send(()).unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(8));
            Ok(())
        })
        .unwrap();
    });
    started.await.unwrap();
    let preview =
        |duration| app.preview_until(library.clone(), target(&paper), Instant::now() + duration);
    let short = Duration::from_millis(80);
    let response = tokio::time::timeout(Duration::from_secs(2), preview(short))
        .await
        .unwrap();
    assert!(matches!(response, Err(Error::PdfPreviewTimeout)));
    settled(&app).await;
    // Simulate a client disappearing before the service's own deadline.
    assert!(
        tokio::time::timeout(short, preview(DEADLINE))
            .await
            .is_err()
    );
    settled(&app).await;
    assert!(!holder.is_finished());
    release.send(()).unwrap();
    holder.join().unwrap();
    assert!(
        library
            .preview_source("a", &paper.id, &paper.imported_at, 1, || true)
            .unwrap()
            .is_some()
    );
}

#[test]
fn blocking_queue_is_inside_deadline_but_cleanup_keeps_its_slots() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let (_data, library, paper) = library();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let (ready, started) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let holder = tokio::task::spawn_blocking(move || {
            ready.send(()).unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(8));
        });
        started.await.unwrap();
        let queued = app.preview_until(
            library.clone(),
            target(&paper),
            Instant::now() + Duration::from_millis(80),
        );
        let response = tokio::time::timeout(Duration::from_secs(2), queued)
            .await
            .unwrap();
        assert!(matches!(response, Err(Error::PdfPreviewTimeout)));
        assert_eq!(app.preview_jobs.available_permits(), 0);
        assert_eq!(app.jobs.available_permits(), 3);
        assert!(matches!(
            app.preview_until(library.clone(), target(&paper), Instant::now() + DEADLINE)
                .await,
            Err(Error::Busy)
        ));
        release.send(()).unwrap();
        holder.await.unwrap();
        settled(&app).await;
        let invalid = Target {
            page: 0,
            ..target(&paper)
        };
        assert!(matches!(
            app.preview_until(library, invalid, Instant::now() + DEADLINE)
                .await,
            Err(Error::Library(LibraryError::PageNotFound))
        ));
        settled(&app).await;
    });
}
