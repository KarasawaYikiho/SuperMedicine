use super::*;

fn sample() -> Value {
    json!({"title":"Change over time","x_label":"Week","y_label":"Count",
        "x":[0,1,4,5],"series":[{"name":"A","values":[2,3,null,6]}]})
}
fn render(input: Value) -> (svg::Chart, Audit) {
    let data: Spec = serde_json::from_value(input).unwrap();
    data.validate().unwrap();
    let mut audit = Audit::default();
    let chart = svg::render(&data, &Style::new(&data).unwrap(), &mut audit).unwrap();
    (chart, audit)
}

#[test]
fn rejects_paths_schema_mismatches_unordered_lines_and_illegal_colors() {
    for (name, value) in [
        ("basename", json!("result")),
        ("data_path", json!("file.csv")),
        ("formats", json!(["jpg"])),
        ("x", json!([1, 2, 4])),
        ("x", json!([1, 2, 1, 4])),
        ("width_mm", json!(5)),
        ("y_range", json!([0, 3])),
        (
            "series",
            json!([{"name":"A","color":"url(#a)","values":[1,2,3,4]}]),
        ),
        ("series", json!([{"name":"A","values":[1,"2",3,4]}])),
    ] {
        let mut data = sample();
        data[name] = value;
        assert!(validate("figure.workflow", &data).is_err(), "{name}");
        assert!(execute("figure.workflow", data).is_err(), "{name}");
    }
}
#[test]
fn non_rendering_preview_rejects_oversized_png_and_all_missing_measurements() {
    let mut data = sample();
    data["width_mm"] = json!(300);
    data["height_mm"] = json!(300);
    data["dpi"] = json!(1200);
    data["formats"] = json!("png");
    assert!(validate("figure-export.export", &data).is_err());
    data["formats"] = json!("svg");
    assert!(validate("figure-export.export", &data).is_ok());
    assert!(validate("figure-qa.preview", &data).is_ok());
    data["series"][0]["values"] = json!([null, null, null, null]);
    assert!(validate("figure.workflow", &data).is_err());
    assert!(validate("figure-profile.profile", &data).is_ok());
}
#[test]
fn editable_text_is_xml_escaped_and_missing_points_break_the_path() {
    let mut input = sample();
    input["title"] = json!("</text><script>alert('x')</script>&");
    let (chart, audit) = render(input);
    assert!(chart.svg.contains("&lt;script&gt;"));
    assert!(!chart.svg.contains("<script"));
    assert!(!chart.svg.contains("href="));
    assert!(chart.svg.contains("width=\"127mm\""));
    assert_eq!(chart.svg.matches("stroke=\"#006995\"").count(), 1);
    assert_eq!(audit.report()["verdict"], "WARN");
}
#[test]
fn visible_label_collisions_warn_for_categories_and_reject_ambiguous_legends() {
    let data = json!({"kind":"bar","x_label":"Group","y_label":"Score",
        "labels":["Group A"," Group  A "],"series":[{"name":"A","values":[0,7]}]});
    let (chart, audit) = render(data);
    assert_eq!(audit.report()["verdict"], "WARN");
    assert!(audit.report().to_string().contains("横轴标签有重复"));
    assert_eq!(chart.svg.matches(r##"fill="#006995""##).count(), 3);
    let data = json!({"series":[{"name":"Group A","values":[1,2]},
        {"name":"Group  A","values":[2,3]}]});
    assert!(validate("figure.workflow", &data).is_err());
    assert!(
        validate(
            "figure-layout.labels",
            &json!({"labels":["Panel A","Panel  A"]})
        )
        .is_err()
    );
}

#[test]
fn panel_names_cross_two_and_three_character_boundaries() {
    let out = execute("figure-layout.labels", json!({"count":1000})).unwrap();
    let labels = &out["output"]["labels"];
    assert_eq!(labels[25], "z");
    assert_eq!(labels[26], "aa");
    assert_eq!(labels[701], "zz");
    assert_eq!(labels[702], "aaa");
    assert_eq!(labels[728], "aba");
    assert_eq!(panel(2, Journal::Ieee), "(b)");
    assert_eq!(panel(2, Journal::Science), "B");
}
#[test]
fn numerical_profile_outliers_are_independent_of_a_common_offset() {
    for (data, expected) in [
        (vec![0., 1., 1., 2.], 0),
        (vec![0., 1., 1., 3.], 1),
        (vec![0., 1., 1., 2., 4.], 1),
        (vec![0., 1., 2., 7.], 0),
        (vec![0., 0., 0., 0., 2., 5.], 1),
    ] {
        for base in [0., -1e16, 1e16] {
            let mut values: Vec<_> = data.iter().map(|v| Some(base + 2. * v)).collect();
            values.insert(1, None);
            let input = json!({"series":[{"name":"A","values":values}]});
            let out = execute("figure-profile.profile", input).unwrap();
            let profile = &out["output"]["profile"]["columns"][0];
            assert_eq!(profile["missing"], 1);
            assert_eq!(profile["n_outliers_iqr"], expected, "{base} {data:?}");
        }
    }
}

#[test]
fn numerical_profile_preserves_quartiles_across_opposite_signs() {
    let base = 1e16;
    let input = json!({"series":[
        {"name":"mid","values":[-base,base+2.,null,null]},
        {"name":"lower","values":[-3.*base,base+2.,2.*base,3.*base]},
        {"name":"upper","values":[-3.*base,-2.*base,-base-2.,3.*base]},
        {"name":"ordinary","values":[2.,4.,6.,8.]}
    ]});
    let out = execute("figure-profile.profile", input).unwrap();
    let columns = &out["output"]["profile"]["columns"];
    assert_eq!(columns[0]["median"], 1.);
    assert_eq!(columns[1]["q1"], 1.5);
    assert_eq!(columns[2]["q3"], -1.5);
    assert_eq!(columns[3]["q1"], 3.5);
    assert_eq!(columns[3]["median"], 5.);
    assert_eq!(columns[3]["q3"], 6.5);
}

#[test]
fn profile_preserves_small_differences_and_uses_only_complete_pairs() {
    let out = execute(
        "figure-profile.profile",
        json!({"series":[
            {"name":"x","values":[1e16,10000000000000002_u64,null]},
            {"name":"y","values":[4,2,1]},
            {"name":"z","values":[0.1,0.1,0.1]}
        ]}),
    )
    .unwrap();
    let profile = &out["output"]["profile"];
    assert_eq!(profile["columns"][0]["sd"], 2_f64.sqrt());
    assert_eq!(profile["columns"][2]["sd"], 0.);
    let pair = &profile["pearson_pairwise_complete"][0];
    assert_eq!(pair["n"], 2);
    assert!((pair["r"].as_f64().unwrap() + 1.).abs() < 1e-12);
    assert!(profile["pearson_pairwise_complete"][1]["r"].is_null());
}

#[test]
fn explicit_png_does_not_request_svg_and_heatmap_cannot_hide_identical_ticks() {
    let mut input = sample();
    input["formats"] = json!("png");
    let (spec, _, png) = prepare("figure-export.export", &input).unwrap();
    assert!(png && !spec.svg());
    input["formats"] = json!(["png", "svg"]);
    let (spec, _, png) = prepare("figure-export.export", &input).unwrap();
    assert!(png && spec.svg());
    let heat =
        json!({"kind":"heatmap","series":[{"name":"X","values":[1e16,10000000000000002_u64]}]});
    assert!(execute("figure.workflow", heat).is_err());
}

#[test]
fn pairwise_profile_distinguishes_missing_from_zero() {
    let out = execute(
        "figure-profile.profile",
        json!({"series":[
            {"name":"A","values":[0,1,2,null]},{"name":"B","values":[2,4,6,8]}
        ]}),
    )
    .unwrap();
    let profile = &out["output"]["profile"];
    assert_eq!(profile["columns"][0]["missing"], 1);
    assert_eq!(profile["columns"][0]["mean"], 1.0);
    assert_eq!(profile["columns"][0]["sd"], 1.0);
    let pair = &profile["pearson_pairwise_complete"][0];
    assert_eq!(pair["n"], 3);
    assert!((pair["r"].as_f64().unwrap() - 1.).abs() < 1e-12);
}
#[test]
fn linear_axes_are_bounded_and_heatmap_marks_missing_cells() {
    let mut input = json!({"kind":"bar","labels":["A","B","C"],"series":[
        {"name":"Alpha","values":[-1,null,3]},{"name":"Beta","values":[1,2,3]}
    ]});
    let (a, _) = render(input.clone());
    let (b, _) = render(input.clone());
    assert_eq!(a.svg, b.svg);
    assert!(!a.svg.contains("NaN") && !a.svg.contains("Infinity"));
    input["kind"] = json!("heatmap");
    let (heat, _) = render(input);
    assert_eq!(heat.svg.matches("stroke=\"#888888\"").count(), 2);
}
#[test]
fn zero_baseline_and_all_missing_values_are_not_fabricated() {
    assert!(
        execute(
            "figure.workflow",
            json!({"kind":"bar","y_range":[1,4],"series":[{"name":"A","values":[2,3]}]})
        )
        .is_err()
    );
    assert!(
        execute(
            "figure.workflow",
            json!({"series":[{"name":"A","values":[null,null]}]})
        )
        .is_err()
    );
}
#[test]
fn svg_export_has_audit_and_never_produces_a_fake_file_path() {
    let out = execute("figure-export.export", sample()).unwrap();
    let report = &out["output"];
    assert_eq!(report["audit"]["scope"], "generated_chart");
    assert!(report.get("path").is_none());
    assert!(report.get("png_base64").is_none());
    assert!(report["svg"].as_str().unwrap().starts_with("<svg "));
}
