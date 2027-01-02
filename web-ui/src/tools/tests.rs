use super::report::{exports, table};
use serde_json::json;

#[test]
fn projection_and_contingency_tables_do_not_fall_back_to_missing_counts() {
    let contingency = json!({"observed":[[1,2],[3,4]],"levels":[["x","y"],["positive","negative"]],"missing":[{"column":"x","missing":0,"missing_rate":0}]});
    let data = table(&contingency, 10).unwrap();
    assert_eq!(data.heading, ["观测频数", "positive", "negative"]);
    assert_eq!(data.rows[1], ["y", "3", "4"]);
    let profile = json!({"profile":{"columns":[{"name":"first","n":4,"mean":3.5}]}});
    assert_eq!(table(&profile, 10).unwrap().rows[0][3], "3.5");
    let km = json!({"time_points":[{"time":1,"at_risk":3,"events":1,"censored":0,"survival_prob":0.667}]});
    assert_eq!(table(&km, 10).unwrap().rows[0][4], "0.667");
}

#[test]
fn exported_tool_csv_keeps_large_measured_values_reusable() {
    let out =
        json!({"profile":{"columns":[{"name":"A","n":1,"mean":1_000_000_000_000_000_128_f64}]}});
    let data = table(&out, 1).unwrap();
    let value = &data.rows[0][3];
    assert_eq!(value, "1000000000000000128.0");
    assert!(data.csv().contains(value));
    assert_eq!(
        crate::statistics::numeric_json::parse(value).unwrap(),
        out["profile"]["columns"][0]["mean"]
    );
}

#[test]
fn contingency_preview_and_csv_distinguish_numeric_and_text_levels() {
    let out = json!({"levels":[["1",1],[2,"2"]],"observed":[[2,1],[3,1]]});
    let preview = table(&out, 1).unwrap();
    assert_eq!(preview.heading, ["观测频数", "数值 · 2", "文本 · 2"]);
    assert_eq!(preview.rows[0], ["文本 · 1", "2", "1"]);
    let full = table(&out, usize::MAX).unwrap();
    assert_eq!(preview.heading, full.heading);
    assert_eq!(preview.rows[0], full.rows[0]);
    assert_eq!(full.rows[1], ["数值 · 1", "3", "1"]);
    assert_eq!(
        full.csv(),
        "\u{feff}\"观测频数\",\"数值 · 2\",\"文本 · 2\"\r\n\"文本 · 1\",\"2\",\"1\"\r\n\"数值 · 1\",\"3\",\"1\"\r\n"
    );
}

#[test]
fn quality_and_claim_checks_disable_every_download() {
    for bad in [
        json!({"status":"error"}),
        json!({"output":{"audit":{"verdict":"FAIL"}}}),
        json!({"output":{"plot":{"audit":{"verdict":"FAIL"}}}}),
        json!({"output":{"validation":{"status":"error"}}}),
        json!({"output":{"claim_audit_summary":{"gate_status":"blocked"}}}),
    ] {
        assert!(exports(&bad).is_empty());
    }
}

#[test]
fn plot_exports_are_detected_inside_a_projection() {
    let report = json!({"output":{"plot":{"svg":"<svg />","png_base64":"iVBORw0KGgo","grayscale_png_base64":"iVBORw0KGgo"},"embedding":[[2,3]],"n":1,"source_rows":[4]}});
    let keys: Vec<_> = exports(&report).into_iter().map(|e| e.0).collect();
    assert_eq!(keys, ["json", "data", "summary", "svg", "png", "gray"]);
    let t = table(&report["output"], 10).unwrap();
    assert_eq!(t.heading, ["原数据行", "UMAP1", "UMAP2"]);
    assert_eq!(t.rows[0], ["4", "2", "3"]);
}

#[test]
fn table_preview_keeps_original_rows_and_csv_preserves_precision() {
    let result = json!({"scores":[[1.1234567891234,-2],[4,5],[6,7]],"source_rows":[1,3,4],"private":"not an output field"});
    let preview = table(&result, 1).unwrap();
    assert_eq!(preview.rows.len(), 1);
    let all = table(&result, usize::MAX).unwrap();
    assert_eq!(all.rows.len(), 3);
    assert_eq!(all.rows[1], ["3", "4", "5"]);
    let csv = all.csv();
    assert!(csv.starts_with('\u{feff}'));
    assert!(csv.contains("\"1.1234567891234\",\"-2\""));
    assert!(!csv.contains("private"));
    assert!(!csv.contains("not an output field"));
    assert!(table(&json!({"scores":[[1,2],[3]]}), 10).is_none());
}

#[test]
fn csv_quotes_formula_like_column_labels_without_altering_negative_numbers() {
    let result = json!({"series":[{"column":" =SUM(\"A\")","z_score":[-2,0,2],"min_max":[0,0.5,1]}],"source_rows":[1,2,3]});
    let csv = table(&result, 3).unwrap().csv();
    assert!(csv.contains("\"' =SUM(\"\"A\"\") · 标准分数\""));
    assert!(csv.contains("\"1\",\"-2\",\"0\""));
}
