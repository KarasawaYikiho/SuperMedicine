use super::*;
use crate::figure::{execute, validate};

fn file(format: &str, data: &[u8]) -> Value {
    json!({"format":format,"base64":STANDARD.encode(data)})
}
fn inspect(ext: &str, data: &[u8]) -> Result<Value> {
    execute("figure-check.audit", json!({"file":file(ext,data)}))
}
fn png_data() -> Vec<u8> {
    let mut bytes = vec![];
    {
        let mut encoder = png::Encoder::new(&mut bytes, 300, 150);
        encoder.set_pixel_dims(Some(png::PixelDimensions {
            xppu: 11811,
            yppu: 11811,
            unit: png::Unit::Meter,
        }));
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![23; 300 * 150]).unwrap();
        writer.finish().unwrap();
    }
    bytes
}
#[test]
fn png_verifies_pixels_resolution_and_target_without_echoing_a_path() {
    let mut bytes = png_data();
    let pass = inspect("png", &bytes).unwrap();
    assert_eq!(pass["output"]["audit"]["scope"], "existing_file");
    assert_eq!(pass["output"]["verdict"], "PASS");
    assert_eq!(pass["output"]["size_px"], json!([300, 150]));
    assert!(pass["output"].get("path").is_none());
    assert!(!pass.to_string().contains("base64"));
    for options in [json!({"min_dpi":600}), json!({"target_inches":[4,2]})] {
        let mut params = options;
        params["file"] = file("png", &bytes);
        let out = execute("figure-check.audit", params).unwrap();
        assert_eq!(out["output"]["audit"]["verdict"], "FAIL");
        assert_eq!(out["status"], "error");
    }
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    assert!(inspect("png", &bytes).is_err());
    assert!(inspect("png", &bytes[..middle]).is_err());
}

#[test]
fn passive_vector_checks_never_render_or_dereference_supplied_markup() {
    let data=br#"<svg width="50.8mm" height="72pt" viewBox="0 0 144 72"><text x="8" y="12">test</text></svg>"#;
    let checked = inspect("svg", data).unwrap();
    let output = &checked["output"];
    assert_eq!(output["text_nodes"], 1);
    assert!((output["size_inches"][0].as_f64().unwrap() - 2.).abs() < 1e-10);
    assert_eq!(output["verdict"], "PASS");
    assert!(output.get("svg").is_none());
    let active = br#"<svg><script>unsafe()</script><image href="file:///private-file"/></svg>"#;
    let blocked = inspect("svg", active).unwrap();
    assert_eq!(blocked["output"]["verdict"], "FAIL");
    assert!(!blocked.to_string().contains("private-file"));
    assert_eq!(
        inspect(
            "svg",
            br#"<svg><image href="data:image/png;base64,AA=="/></svg>"#
        )
        .unwrap()["output"]["embedded_images"],
        1
    );
    for bad in [
        b"<svg>".as_slice(),
        b"<svg/><svg/>",
        b"<html/>",
        b"<svg><text></svg>",
        br#"<svg viewBox="0 0 0 20"/>"#,
    ] {
        assert!(inspect("svg", bad).is_err());
    }
    let eps = inspect(
        "eps",
        b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 144 72\n%%EOF",
    )
    .unwrap();
    assert_eq!(eps["output"]["size_inches"], json!([2., 1.]));
    assert_eq!(eps["output"]["verdict"], "WARN");
}

#[test]
fn pdf_font_audit_detects_type_three_and_non_embedded_page_resources() {
    use pdf_extract::{Dictionary, Document, Object};
    let mut doc = Document::with_version("1.5");
    let mut font = Dictionary::new();
    font.set("Type", Object::Name(b"Font".to_vec()));
    font.set("Subtype", Object::Name(b"Type3".to_vec()));
    let f1 = doc.add_object(font.clone());
    font.set("Subtype", Object::Name(b"TrueType".to_vec()));
    let f2 = doc.add_object(font);
    let pages = doc.new_object_id();
    let mut fonts = Dictionary::new();
    fonts.set("F1", f1);
    fonts.set("F2", f2);
    let mut resources = Dictionary::new();
    resources.set("Font", fonts);
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", pages);
    page.set("Resources", resources);
    let page_id = doc.add_object(page);
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"Pages".to_vec()));
    dict.set("Kids", vec![Object::Reference(page_id)]);
    dict.set("Count", 1_i64);
    doc.objects.insert(pages, Object::Dictionary(dict));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", pages);
    let root = doc.add_object(catalog);
    doc.trailer.set("Root", root);
    let mut raw = Vec::new();
    doc.save_to(&mut raw).unwrap();
    let out = inspect("pdf", &raw).unwrap();
    assert_eq!(
        out["output"]["fonts"],
        json!({"checked":2,"unembedded":1,"type3":1})
    );
    assert_eq!(out["output"]["verdict"], "FAIL");
}

#[test]
fn file_workflow_round_trips_spec_and_places_multiple_labels() {
    let csv = "id,\"time\",name,\"score, A\"\r\n1,0,A,2\r\n2,2,B,\r\n3,4,C,4\r\n";
    let p = json!({"file":file("csv",csv.as_bytes()),"x_column":"time","columns":["score, A"],
        "title":"Trial","y_label":"Score","description":"Safe <test> & text","panel_label":"z"});
    validate("figure.workflow", &p).unwrap();
    let report = execute("figure.workflow", p).unwrap();
    let out = &report["output"];
    assert_eq!(out["spec"]["series"][0]["values"], json!([2., null, 4.]));
    assert_eq!(out["steps"]["step_1_profile"]["source"]["format"], "csv");
    assert_eq!(out["steps"]["step_7_export"]["formats"], json!(["svg"]));
    assert_eq!(
        out["steps"]["step_6_layout_labels"]["labels_placed"],
        json!(["z"])
    );
    assert!(
        out["svg"]
            .as_str()
            .unwrap()
            .contains("<desc>Safe &lt;test&gt; &amp; text</desc>")
    );
    let stored = serde_json::to_vec(&report).unwrap();
    let mark = execute(
        "figure-layout.labels",
        json!({"file":file("json",&stored),"labels":["(F)"]}),
    )
    .unwrap();
    assert_eq!(mark["output"]["fig"]["series"], out["spec"]["series"]);
    assert!(
        mark["output"]["svg"]
            .as_str()
            .unwrap()
            .contains(">(F)</text>")
    );
    let composed = execute(
        "figure-layout.labels",
        json!({"panels":[out["spec"],out["spec"]],"style":"upper_paren","columns":2}),
    )
    .unwrap();
    assert_eq!(composed["output"]["labels_placed"], json!(["(A)", "(B)"]));
    let svg = composed["output"]["svg"].as_str().unwrap();
    assert!(svg.contains("x=\"127mm\"") && svg.contains(">(B)</text>"));
    assert!(inspect("svg", svg.as_bytes()).is_ok());
}

#[test]
fn workflow_stops_at_qa_before_exporting_unreadable_categories() {
    let names: Vec<_> = (1..=128).map(|i| format!("category {i}")).collect();
    let report = execute(
        "figure.workflow",
        json!({
            "kind":"bar","labels":names,"series":[{"name":"Values","values":vec![2;128]}],
            "formats":["svg","png"]
        }),
    )
    .unwrap();
    let out = &report["output"];
    assert_eq!(out["failed_steps"], json!(["step_6_qa"]));
    assert_eq!(out["steps"]["step_7_export"]["status"], "skipped");
    assert_eq!(out["steps"]["step_7_export"]["formats"], json!([]));
    assert!(out.get("svg").is_none() && out.get("png_base64").is_none());
}

#[test]
fn rejects_inconsistent_files_options_and_host_paths() {
    for (action, req) in [
        ("figure-check.audit", json!({"path":"private.png"})),
        (
            "figure-check.audit",
            json!({"file":{"format":"png","path":"private.png"}}),
        ),
        (
            "figure-check.audit",
            json!({"file":file("png",b"abc"),"target_inches":[0,2]}),
        ),
        (
            "figure-check.audit",
            json!({"file":file("png",b"abc"),"target_inches":[0.001,2]}),
        ),
        (
            "figure-check.audit",
            json!({"file":file("png",b"abc"),"min_dpi":0}),
        ),
        (
            "figure-check.audit",
            json!({"file":{"format":"png","base64":"A".repeat(FILE_LIMIT.div_ceil(3)*4+1)}}),
        ),
        ("figure-check.audit", json!({"file":file("txt",b"abc")})),
        (
            "figure.workflow",
            json!({"file":file("csv",b"x,y\n1,2\n3\n")}),
        ),
        (
            "figure.workflow",
            json!({"file":file("csv",b"x,y\n1,2\n"),"x":[0]}),
        ),
        (
            "figure.workflow",
            json!({"file":file("tsv",b"x\tx\n1\t2\n")}),
        ),
        (
            "figure.workflow",
            json!({"file":file("tsv",b"x\ty\n1\t1e-400\n")}),
        ),
        ("figure-layout.labels", json!({"labels":["B","B"]})),
        (
            "figure-layout.labels",
            json!({"fig":{"path":"private.png"}}),
        ),
        ("figure-layout.labels", json!({"count":3,"columns":1})),
    ] {
        assert!(validate(action, &req).is_err(), "{action}");
        assert!(execute(action, req).is_err(), "{action}");
    }
}

#[test]
fn tiff_and_jpeg_read_sizes_and_cannot_hide_lossy_compression() {
    let mut tiff = b"II*\0\x08\0\0\0\x04\0".to_vec();
    for (tag, n) in [(256_u16, 1_u32), (257, 1), (273, 62), (279, 1)] {
        tiff.extend(tag.to_le_bytes());
        tiff.extend([4, 0, 1, 0, 0, 0]);
        tiff.extend(n.to_le_bytes());
    }
    tiff.extend([0, 0, 0, 0, 8]);
    assert_eq!(
        inspect("tiff", &tiff).unwrap()["output"]["size_px"],
        json!([1, 1])
    );
    tiff.pop();
    assert!(inspect("tiff", &tiff).is_err());
    let jpeg=b"\xff\xd8\xff\xc0\x00\x0b\x08\x00\x0c\x00\x15\x01\x01\x11\x00\xff\xda\x00\x08\x01\x01\x00\x00\x3f\x00\x00\xff\xd9";
    let verdict = inspect("jpeg", jpeg).unwrap();
    assert_eq!(verdict["output"]["size_px"], json!([21, 12]));
    assert_eq!(verdict["output"]["verdict"], "FAIL");
}
