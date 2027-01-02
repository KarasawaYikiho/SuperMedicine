use super::*;

fn document() -> Vec<u8> {
    use pdf_extract::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1",
        "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding"
    });
    let stream = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /F1 12 Tf 40 700 Td (Enrollment report) Tj ET\n".to_vec(),
    ));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Contents" => stream,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } }
    });
    doc.objects.insert(
        pages,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Count" => 1_i64, "Kids" => vec![Object::Reference(page)]
        }),
    );
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
    doc.trailer.set("Root", catalog);
    let mut data = Vec::new();
    doc.save_to(&mut data).unwrap();
    data
}

#[test]
fn cancelled_pdf_upload_will_not_commit_after_the_request_is_gone() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let ws = app.library.create_workspace("study", None).unwrap();
        let server = router(app.clone(), 8421);
        let upload = || {
            let request = HttpRequest::builder()
                .method("POST")
                .uri("/api/v1/workspaces/study/papers/upload?filename=study.PDF")
                .header("host", "127.0.0.1:8421")
                .header("x-supermedicine", "1")
                .header("x-workspace-instance", &ws.instance_id)
                .body(Body::from(document()))
                .unwrap();
            server.clone().oneshot(request)
        };

        // Hold the only worker until after the request future has been dropped.
        // A second blocking job acts as a fence, with no timing assumptions.
        let (started, running) = tokio::sync::oneshot::channel();
        let (release, gate) = std::sync::mpsc::sync_channel(1);
        let blocker = tokio::task::spawn_blocking(move || {
            started.send(()).unwrap();
            gate.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
        });
        running.await.unwrap();
        let mut request = Box::pin(upload());
        assert!(futures_util::poll!(&mut request).is_pending());
        drop(request);
        release.send(()).unwrap();
        blocker.await.unwrap();
        tokio::task::spawn_blocking(|| {}).await.unwrap();
        let papers = app.library.papers("study").unwrap();
        assert!(papers.is_empty());
        assert!(
            app.library
                .search("study", "Enrollment", 1)
                .unwrap()
                .is_empty()
        );
        assert_eq!(upload().await.unwrap().status(), StatusCode::OK);
        assert_eq!(app.library.papers("study").unwrap().len(), 1);
        assert_eq!(
            app.library.search("study", "Enrollment", 1).unwrap().len(),
            1
        );
    });
}
