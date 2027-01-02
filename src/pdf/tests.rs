use base64::{Engine as _, engine::general_purpose::STANDARD};
use pdf_extract::{
    Document, EncryptionState, EncryptionVersion, Object, ObjectId, Permissions, Stream, dictionary,
};
use serde_json::{Value, json};

use crate::library::Library;

const FIRST: &str = "BT /F1 12 Tf 40 700 Td (alpha) Tj ET\n";
const LAST: &str = "BT /F1 12 Tf 40 700 Td (omega) Tj ET\n";

fn fixture(operations: &[Option<&str>]) -> (Document, ObjectId, Vec<ObjectId>) {
    let mut doc = Document::with_version("1.5");
    let root = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"Helvetica", "Encoding"=>"WinAnsiEncoding"
    });
    let mut ids = Vec::new();
    for op in operations {
        let mut page = dictionary! {
            "Type"=>"Page", "Parent"=>root, "MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()]
        };
        if let Some(text) = op {
            let id = doc.add_object(Stream::new(dictionary! {}, text.as_bytes().to_vec()));
            page.set("Contents", id);
        }
        ids.push(doc.add_object(page));
    }
    let kids = ids
        .iter()
        .copied()
        .map(Object::Reference)
        .collect::<Vec<_>>();
    let node = dictionary! {
        "Type"=>"Pages", "Count"=>ids.len() as i64, "Kids"=>kids,
        "Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}
    };
    doc.objects.insert(root, Object::Dictionary(node));
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    doc.trailer.set("Root", catalog);
    (doc, root, ids)
}

fn bytes(mut doc: Document) -> Vec<u8> {
    let mut raw = Vec::new();
    doc.save_to(&mut raw).unwrap();
    raw
}

fn inspect(raw: &[u8]) -> Option<Value> {
    crate::figure::execute(
        "figure-check.audit",
        json!({"file":{"format":"pdf","base64":STANDARD.encode(raw)}}),
    )
    .ok()
    .map(|v| v["output"].clone())
}

fn library() -> (tempfile::TempDir, Library) {
    let temp = tempfile::tempdir().unwrap();
    let lib = Library::open(temp.path()).unwrap();
    lib.create_workspace("sample", None).unwrap();
    (temp, lib)
}

fn rejected(lib: &Library, raw: &[u8]) {
    let result = lib.import_bytes("sample", "invalid.pdf", raw).unwrap();
    assert_eq!(result.paper.status, "imported_with_index_error");
    assert_eq!(result.paper.pages, 0);
    assert_eq!(lib.original("sample", &result.paper.id).unwrap(), raw);
    assert!(!result.warnings.is_empty());
}

#[test]
fn absent_contents_is_a_blank_page_and_parent_fonts_are_audited() {
    let (_dir, lib) = library();
    let (mut doc, _, ids) = fixture(&[Some(FIRST), None, Some(LAST)]);
    let last = doc.get_dictionary_mut(ids[2]).unwrap();
    let stream = last.get(b"Contents").unwrap().clone();
    last.set("Contents", vec![stream]);
    let raw = bytes(doc);
    let result = lib.import_bytes("sample", "study.pdf", &raw).unwrap();
    assert_eq!(result.paper.pages, 3);
    assert!(
        lib.page("sample", &result.paper.id, 2)
            .unwrap()
            .trim()
            .is_empty()
    );
    assert_eq!(lib.search("sample", "omega", 3).unwrap()[0].page, 3);
    assert_eq!(
        inspect(&raw).unwrap()["fonts"],
        json!({"checked":3,"type3":0,"unembedded":3})
    );
}

#[test]
fn inconsistent_page_tree_and_missing_streams_never_produce_partial_evidence() {
    let (_dir, lib) = library();
    for case in [
        "count",
        "parent",
        "duplicate",
        "missing",
        "missing_array",
        "missing_page",
    ] {
        let (mut doc, root, ids) = fixture(&[Some(FIRST), Some(LAST)]);
        let missing = Object::Reference((999, 0));
        let last = doc.get_dictionary_mut(ids[1]).unwrap();
        match case {
            "parent" => last.set("Parent", ids[0]),
            "missing" => last.set("Contents", missing),
            "missing_array" => {
                let valid = last.get(b"Contents").unwrap().clone();
                last.set("Contents", vec![valid, missing]);
            }
            "count" => doc.get_dictionary_mut(root).unwrap().set("Count", 3_i64),
            "duplicate" => doc
                .get_dictionary_mut(root)
                .unwrap()
                .set("Kids", vec![Object::Reference(ids[0]); 2]),
            "missing_page" => doc
                .get_dictionary_mut(root)
                .unwrap()
                .set("Kids", vec![Object::Reference(ids[0]), missing]),
            _ => unreachable!(),
        }
        let raw = bytes(doc);
        rejected(&lib, &raw);
        assert!(inspect(&raw).is_none(), "{case}");
    }
    let (doc, _, _) = fixture(&[Some(FIRST), Some("BT /F1 12 Tf (unfinished")]);
    rejected(&lib, &bytes(doc));
    let (mut doc, _, ids) = fixture(&[Some(FIRST), Some(LAST)]);
    let id = doc.get_page_contents(ids[1])[0];
    let Object::Stream(stream) = doc.get_object_mut(id).unwrap() else {
        unreachable!()
    };
    stream.dict.set("Filter", "UnknownFilter");
    rejected(&lib, &bytes(doc));
    assert!(lib.search("sample", "alpha", 3).unwrap().is_empty());
}

#[test]
fn image_pixels_never_become_evidence_and_the_ocr_text_stays_searchable() {
    let (_dir, lib) = library();
    let (mut doc, root, _) = fixture(&[Some(
        "/Scan Do BT /F1 12 Tf 3 Tr 40 700 Td (recognized) Tj ET\n",
    )]);
    let pixels = b"BT /F1 12 Tf 40 600 Td (pixelmarker) Tj ET\n";
    let image = doc.add_object(Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Image","Width"=>pixels.len() as i64,"Height"=>1,
            "BitsPerComponent"=>8,"ColorSpace"=>"DeviceGray"
        },
        pixels.to_vec(),
    ));
    doc.get_dictionary_mut(root)
        .unwrap()
        .get_mut(b"Resources")
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("XObject", dictionary! {"Scan"=>image});
    let raw = bytes(doc);
    let saved = lib.import_bytes("sample", "ocr.pdf", &raw).unwrap();
    assert_eq!(lib.original("sample", &saved.paper.id).unwrap(), raw);
    assert_eq!(
        lib.page("sample", &saved.paper.id, 1).unwrap().trim(),
        "recognized"
    );
    assert!(lib.search("sample", "pixelmarker", 5).unwrap().is_empty());
    assert_eq!(lib.search("sample", "recognized", 5).unwrap().len(), 1);
}

fn make_font(doc: &mut Document) -> ObjectId {
    let cmap = b"/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def
/CMapName /Adobe-Identity-UCS def
/CMapType 2 def
1 begincodespacerange
<0000> <FFFF>
endcodespacerange
4 beginbfchar
<0001> <4E2D>
<0002> <6587>
<0003> <533B>
<0004> <5B66>
endbfchar
endcmap
CMapName currentdict /CMap defineresource pop
end
end
";
    let to_unicode = doc.add_object(Stream::new(dictionary! {}, cmap.to_vec()));
    let descriptor = doc.add_object(dictionary! {
        "Type" => "FontDescriptor", "FontName" => "SyntheticCID", "Flags" => 4,
        "FontBBox" => vec![0.into(),(-250).into(),1000.into(),900.into()],
        "Ascent" => 900, "Descent" => -250, "CapHeight" => 730, "ItalicAngle" => 0, "StemV" => 70
    });
    let cid = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "SyntheticCID", "DW" => 1000,
        "FontDescriptor" => descriptor, "CIDToGIDMap" => "Identity",
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"), "Supplement" => 0
        }
    });
    doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "SyntheticCID",
        "Encoding" => "Identity-H", "DescendantFonts" => vec![cid.into()], "ToUnicode" => to_unicode
    })
}

#[test]
fn page_output_resets_layout_and_font_scope_even_after_blank_pages() {
    let (_dir, lib) = library();
    let lines = "BT /F1 12 Tf 30 690 Td (one) Tj 0 -18 Td (two) Tj ET\n";
    let (mut doc, _, ids) = fixture(&[
        Some(lines),
        Some(lines),
        None,
        Some("BT /F1 12 Tf 40 30 Td <0001000200030004> Tj ET\n"),
        Some(LAST),
    ]);
    // F1 has a different meaning on the fourth page only.
    let font = make_font(&mut doc);
    doc.get_dictionary_mut(ids[3]).unwrap().set(
        "Resources",
        dictionary! {
            "Font"=>dictionary!{"F1"=>font}
        },
    );
    doc.compress();
    let raw = bytes(doc);
    let result = lib.import_bytes("sample", "pages.pdf", &raw).unwrap();
    assert_eq!(result.paper.pages, 5);
    let doc = Document::load_mem(&raw).unwrap();
    for number in 1..=5 {
        let mut expected = String::new();
        let mut output = pdf_extract::PlainTextOutput::new(&mut expected);
        pdf_extract::output_doc_page(&doc, &mut output, number).unwrap();
        assert_eq!(
            lib.page("sample", &result.paper.id, number).unwrap(),
            expected
        );
    }
    assert_eq!(lib.search("sample", "医学", 1).unwrap()[0].page, 4);
    assert_eq!(lib.search("sample", "omega", 1).unwrap()[0].page, 5);
}

#[test]
fn compressed_and_plain_page_streams_keep_their_order() {
    let (_dir, lib) = library();
    let (mut doc, _, ids) = fixture(&[None]);
    let mut first = Stream::new(dictionary! {}, FIRST.repeat(5).into_bytes());
    first.compress().unwrap();
    assert!(first.dict.has(b"Filter"));
    let left = doc.add_object(first);
    let right = doc.add_object(Stream::new(dictionary! {}, LAST.as_bytes().to_vec()));
    doc.get_dictionary_mut(ids[0]).unwrap().set(
        "Contents",
        vec![Object::Reference(left), Object::Reference(right)],
    );
    let raw = bytes(doc);
    let result = lib.import_bytes("sample", "mixed.pdf", &raw).unwrap();
    let text = lib.page("sample", &result.paper.id, 1).unwrap();
    assert_eq!(text.matches("alpha").count(), 5);
    assert!(text.trim_end().ends_with("omega"));
    assert_eq!(lib.original("sample", &result.paper.id).unwrap(), raw);
}

#[test]
fn page_tree_cancellation_never_returns_a_partial_list() {
    let (doc, _, _) = fixture(&[Some(FIRST), None, Some(LAST)]);
    let checks = std::cell::Cell::new(0);
    let stopped = super::pages_while(&doc, 3, || {
        checks.set(checks.get() + 1);
        checks.get() < 3
    });
    assert!(stopped.is_none());
    assert_eq!(super::pages(&doc, 3).unwrap().len(), 3);
}

#[test]
fn cid_text_survives_a_form() {
    let (_dir, lib) = library();
    let (mut doc, root, _) = fixture(&[Some("/Plot Do\n")]);
    let font = make_font(&mut doc);
    let form = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(),0.into(),400.into(),100.into()],
            "Resources" => dictionary!{"Font" => dictionary!{"F2" => font}}
        },
        b"BT /F2 12 Tf 40 30 Td <0001000200030004> Tj ET\n".to_vec(),
    ));
    doc.get_dictionary_mut(root)
        .unwrap()
        .get_mut(b"Resources")
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("XObject", dictionary! {"Plot"=>form});
    let raw = bytes(doc);
    let saved = lib.import_bytes("sample", "chart.pdf", &raw).unwrap();
    assert_eq!(
        lib.page("sample", &saved.paper.id, 1).unwrap().trim(),
        "中文医学"
    );
    assert_eq!(lib.search("sample", "医学", 1).unwrap()[0].page, 1);
}

#[test]
fn excessive_form_depth_rejects_the_whole_document_before_text_output() {
    let (_dir, lib) = library();
    let (mut doc, _, ids) = fixture(&[Some(FIRST), Some("/Plot Do\n")]);
    let mut nested = dictionary! {};
    for _ in 0..17 {
        let object = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(),0.into(),400.into(),100.into()],
                "Resources" => nested
            },
            b"/Plot Do\n".to_vec(),
        ));
        nested = dictionary! {"XObject"=>dictionary!{"Plot"=>object}};
    }
    doc.get_dictionary_mut(ids[1])
        .unwrap()
        .set("Resources", nested);
    rejected(&lib, &bytes(doc));
    assert!(lib.search("sample", "alpha", 3).unwrap().is_empty());
}

#[test]
fn empty_password_is_readable_but_encrypted_figures_are_not_certified() {
    let (_dir, lib) = library();
    for password in ["", "synthetic"] {
        let (mut doc, _, _) = fixture(&[Some(FIRST)]);
        doc.trailer.set(
            "ID",
            vec![
                Object::string_literal(b"0123456789abcdef"),
                Object::string_literal(b"fedcba9876543210"),
            ],
        );
        let state = EncryptionState::try_from(EncryptionVersion::V2 {
            document: &doc,
            owner_password: "test owner",
            user_password: password,
            key_length: 128,
            permissions: Permissions::all(),
        })
        .unwrap();
        doc.encrypt(&state).unwrap();
        let raw = bytes(doc);
        assert!(inspect(&raw).is_none());
        if password.is_empty() {
            let result = lib.import_bytes("sample", "open.pdf", &raw).unwrap();
            assert_eq!(
                lib.page("sample", &result.paper.id, 1).unwrap().trim(),
                "alpha"
            );
        } else {
            rejected(&lib, &raw);
        }
    }
}

#[test]
fn nested_and_indirect_chart_labels_keep_their_original_page() {
    for (depth, indirect) in [(1, true), (12, false), (13, false), (16, false)] {
        let (_dir, lib) = library();
        let (mut doc, _, ids) = fixture(&[Some(FIRST), None, Some("/Plot Do\n")]);
        let font = make_font(&mut doc);
        let mut resources = dictionary! {"Font" => dictionary! {"F2" => font}};
        for level in 0..depth {
            let mut subtype = Object::Name(b"Form".to_vec());
            if indirect && level == 0 {
                subtype = Object::Reference(doc.add_object(subtype));
            }
            let content: &[u8] = if level == 0 {
                b"BT /F2 12 Tf 40 30 Td <0001000200030004> Tj ET\n"
            } else {
                b"/Plot Do\n"
            };
            let form = doc.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => subtype, "Resources" => resources,
                    "BBox" => vec![0.into(),0.into(),400.into(),100.into()]
                },
                content.to_vec(),
            ));
            resources = dictionary! {"XObject" => dictionary! {"Plot" => form}};
        }
        doc.get_dictionary_mut(ids[2])
            .unwrap()
            .set("Resources", resources);
        doc.compress();
        let saved = lib
            .import_bytes("sample", "chart.pdf", &bytes(doc))
            .unwrap();
        assert_eq!(saved.paper.pages, 3);
        assert_eq!(
            lib.page("sample", &saved.paper.id, 3).unwrap().trim(),
            "中文医学",
            "depth {depth}, indirect subtype {indirect}"
        );
        assert_eq!(lib.search("sample", "医学", 1).unwrap()[0].page, 3);
    }
}
