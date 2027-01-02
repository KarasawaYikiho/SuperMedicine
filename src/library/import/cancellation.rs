use super::*;
use std::io::Write;

#[test]
fn cancellation_interrupts_text_output_and_denies_the_commit_claim() {
    let owner = Arc::new(());
    let token = Arc::downgrade(&owner);
    let request = ImportRequest(Some(&token));
    let mut writer = TextLimit {
        bytes: Vec::new(),
        remaining: &std::cell::Cell::new(12),
        request,
    };
    writer.write_all(b"alpha").unwrap();
    drop(owner);
    let error = writer.write(b"omega").unwrap_err();
    assert_ne!(error.kind(), io::ErrorKind::Interrupted);
    assert_eq!(writer.bytes, b"alpha");
    assert!(matches!(
        request.claim(),
        Err(LibraryError::ImportCancelled)
    ));
    assert!(matches!(
        Document::parse_requested("x.PDF", b"%PDF-1.4\n", Metadata::default(), request),
        Err(LibraryError::ImportCancelled)
    ));
}

#[test]
fn the_text_budget_is_shared_by_all_pages() {
    let budget = std::cell::Cell::new(9);
    let page = || TextLimit {
        bytes: Vec::new(),
        remaining: &budget,
        request: ImportRequest::default(),
    };
    let (mut first, mut next) = (page(), page());
    first.write_all("医学".as_bytes()).unwrap();
    next.write_all(b"abc").unwrap();
    assert_eq!(budget.get(), 0);
    assert!(next.write(b"x").is_err());
    assert_eq!(next.bytes, b"abc");
}

#[test]
fn commit_claim_pins_the_request_until_the_write_completes() {
    let owner = Arc::new(());
    let token = Arc::downgrade(&owner);
    let request = ImportRequest(Some(&token));
    let lease = request.claim().unwrap();
    drop(owner);
    assert!(request.active());
    drop(lease);
    assert!(!request.active());
    let local = ImportRequest::default();
    assert!(local.active());
    assert!(local.claim().unwrap().is_none());
}

#[test]
fn cancelled_uploads_skip_archiving_but_local_imports_remain_durable() {
    let root = tempfile::tempdir().unwrap();
    let library = Library::open(root.path()).unwrap();
    library.create_workspace("study", None).unwrap();
    let owner = Arc::new(());
    let token = Arc::downgrade(&owner);
    let upload = |filename, bytes: &[u8]| {
        library.import_bytes_for_request(
            "study",
            filename,
            bytes,
            Metadata::default(),
            Some(&token),
        )
    };
    let incomplete = b"%PDF-1.4\n";
    let result = upload("scan.Pdf", incomplete).unwrap();
    assert_eq!(result.paper.status, "imported_with_index_error");
    assert_eq!(
        library.original("study", &result.paper.id).unwrap(),
        incomplete
    );
    drop(owner);
    assert!(matches!(
        upload("other.pDf", b"%PDF-1.7\n"),
        Err(LibraryError::ImportCancelled)
    ));
    for name in [
        "plain.txt",
        "notes.md",
        "source.tex",
        "record.bib",
        "citation.ris",
    ] {
        assert!(matches!(
            upload(name, b"plain text"),
            Err(LibraryError::ImportCancelled)
        ));
    }
    let text = library
        .import_bytes("study", "plain.txt", b"plain text")
        .unwrap();
    assert_eq!(text.paper.status, "imported");
    assert_eq!(library.papers("study").unwrap().len(), 2);
}
