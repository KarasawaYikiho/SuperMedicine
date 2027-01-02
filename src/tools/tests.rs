use super::*;

fn analyze(id: &str, params: Value) -> Result<Value> {
    let mut result = Plan::parse(id, params)?.execute(id)?;
    Ok(result["output"].take())
}

#[test]
fn all_catalog_examples_validate_without_executing() {
    let mut seen = BTreeSet::new();
    for tool in TOOLS {
        assert!(seen.insert(tool.id));
        assert!(Plan::parse(tool.id, tool.example()).is_ok(), "{}", tool.id);
    }
    assert!(scan(Some("python")).is_err());
    assert!(scan(Some("../rust")).is_err());
    assert_eq!(
        scan(None).unwrap()["rust"].as_array().unwrap().len(),
        TOOLS.len()
    );
}

#[test]
fn enable_is_atomic_persistent_and_bound_to_one_workspace_instance() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open(dir.path()).unwrap();
    let ws = lib.create_workspace("a", None).unwrap();
    lib.create_workspace("b", None).unwrap();
    let bound = lib.for_workspace("a", &ws.instance_id);
    let id = "stats.descriptive";
    assert!(enable(&bound, "a", &[id.into(), "rust/../foo".into()]).is_err());
    assert_eq!(list(&lib, "a", None).unwrap()["rust"], json!([]));
    assert!(run(&bound, "a", "rust", id, json!({"data":[1]})).is_err());
    assert_eq!(
        enable(&bound, "a", &[id.into(), format!("rust/{id}")]).unwrap()["added_count"],
        1
    );
    assert_eq!(enable(&bound, "a", &[id.into()]).unwrap()["added_count"], 0);
    assert_eq!(initialize(&bound, "a").unwrap()["enabled"], 1);
    assert!(show(&lib, "b", "rust", id).is_err());
    assert!(show(&lib, "a", "python", id).is_err());
    let fresh = Library::open(dir.path()).unwrap();
    assert_eq!(show(&fresh, "a", "rust", id).unwrap()["id"], id);
    assert_eq!(
        run(&bound, "a", "rust", id, json!({"data":[1,2,3]})).unwrap()["output"]["mean"],
        2.
    );
    fresh.delete_workspace("a", "a").unwrap();
    fresh.create_workspace("a", None).unwrap();
    assert!(enable(&bound, "a", &[id.into()]).is_err());
    assert!(show(&fresh, "a", "rust", id).is_err());
}

#[test]
fn preview_is_explicit_and_does_not_fit_models_or_echo_measurements() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open(dir.path()).unwrap();
    lib.create_workspace("a", None).unwrap();
    let id = "stats.regression";
    enable(&lib, "a", &[id.into()]).unwrap();
    let params = json!({"x":[30451,30451],"y":[2,3]});
    let result = prepare(
        &lib,
        "a",
        "rust",
        id,
        json!({"dry_run":true,"parameters":params}),
    )
    .unwrap();
    assert_eq!(result["executed"], false);
    assert!(!result.to_string().contains("30451"));
    assert!(run(&lib, "a", "rust", id, params).is_err());
    let sample = prepare(
        &lib,
        "a",
        "rust",
        id,
        json!({"dry_run":true,"parameters":{}}),
    )
    .unwrap();
    assert_eq!(sample["uses_example"], true);
    assert!(run(&lib, "a", "rust", id, json!({})).is_err());
    for request in [
        json!({"dry_run":false,"parameters":{}}),
        json!({"dry_run":true,"parameters":{},"script":"x"}),
        json!({"dry_run":true,"parameters":{"x":[1,2],"y":[1]}}),
    ] {
        assert!(prepare(&lib, "a", "rust", id, request).is_err());
    }
}

#[test]
fn unregistered_fields_and_redirected_actions_are_rejected() {
    for tool in TOOLS {
        let mut params = tool.example();
        params["script"] = json!("runner");
        assert!(Plan::parse(tool.id, params).is_err(), "{}", tool.id);
        let mut params = tool.example();
        params["action"] = json!("stats.descriptive");
        assert!(Plan::parse(tool.id, params).is_err(), "{}", tool.id);
    }
    let mut params = lookup("standard.citation.ama").unwrap().1.example();
    params["sources"]["p"]["path"] = json!("x");
    assert!(Plan::parse("standard.citation.ama", params).is_err());
    assert!(
        Plan::parse(
            "standard.prisma",
            json!({"text":"x","claims":[{"text":"x","command":"foo"}]})
        )
        .is_err()
    );
}

#[test]
fn missing_values_are_audited_before_filtering_or_imputation() {
    let mut v = json!({"columns":["x","y"],"rows":[[1,2],[2,null],[3,4]]});
    assert!(analyze("data.descriptive", v.clone()).is_err());
    v["missing"] = json!("drop");
    let dropped = analyze("data.descriptive", v.clone()).unwrap();
    assert_eq!(dropped["source_rows"], json!([1, 3]));
    assert_eq!(dropped["n_original"], 3);
    assert_eq!(dropped["missing"][1]["missing"], 1);
    v["missing"] = json!("mean");
    let imputed = analyze("data.scale", v).unwrap();
    assert_eq!(imputed["series"][1]["z_score"], json!([-1., 0., 1.]));
    let mut blank = json!({"columns":["x"],"rows":[[null],[null]]});
    assert_eq!(
        analyze("data.missing", blank.clone()).unwrap()["missing"][0]["missing_rate"],
        1.
    );
    blank["missing"] = json!("mean");
    assert!(analyze("data.descriptive", blank).is_err());
    for invalid in [
        json!({"columns":["x","x"],"rows":[[1,2]]}),
        json!({"columns":["x","y"],"rows":[[1]]}),
        json!({"columns":["x"],"rows":[[true]]}),
        json!({"columns":["x"],"rows":[[1]],"clusters":3}),
    ] {
        assert!(analyze("data.scale", invalid).is_err());
    }
}

#[test]
fn imputed_midpoints_and_centroids_keep_sub_ulp_precision() {
    let x = 1e16;
    let data = json!({"columns":["x","y"],"rows":[[x,0],[x+2.,2],[null,1]],"missing":"mean"});
    let desc = analyze("data.descriptive", data.clone()).unwrap();
    assert_eq!(desc["series"][0]["std"], 1.);
    assert_eq!(desc["series"][0]["mean_correction"], 1.);
    let scale = analyze("data.scale", data.clone()).unwrap();
    assert_eq!(scale["series"][0]["z_score"], json!([-1., 1., 0.]));
    assert_eq!(scale["series"][0]["min_max"], json!([0., 1., 0.5]));
    let pair = analyze("data.correlation", data.clone()).unwrap();
    for metric in ["pearson", "spearman"] {
        assert!((pair["pairs"][0][metric].as_f64().unwrap() - 1.).abs() < 1e-12);
    }
    let pca = analyze("data.pca", data).unwrap();
    assert!((pca["explained_variance"][0].as_f64().unwrap() - 2.).abs() < 1e-12);
    assert_eq!(pca["center_corrections"][0], 1.);
    let series = analyze(
        "data.time-series",
        json!({
            "columns":["x"],"rows":[[x],[x+2.],[null]],"missing":"mean"
        }),
    )
    .unwrap();
    assert_eq!(series["first_difference_mean"], 0.5);
    let logit = analyze(
        "data.logistic-regression",
        json!({
            "columns":["x","target"],"missing":"mean",
            "rows":[[x,0],[x,0],[x,1],[x+2.,0],[x+2.,1],[x+2.,1],[null,1],[null,0]]
        }),
    )
    .unwrap();
    assert!((logit["coefficient"].as_f64().unwrap() - 2_f64.ln()).abs() < 1e-10);
    assert_eq!(logit["center_correction"], 1.);
    let fit = analyze(
        "data.kmeans",
        json!({
            "columns":["x","y"],"rows":[[x,0],[x+2.,0],[x+100.,0],[x+102.,0]]
        }),
    )
    .unwrap();
    assert_eq!(fit["inertia"], 4.);
    assert_eq!(fit["center_corrections"], json!([[1., 0.], [1., 0.]]));
}

#[test]
fn ties_variance_and_temporal_gaps_have_defined_semantics() {
    let v = json!({"columns":["x","y"],"rows":[[1,1],[1,2],[2,3],[3,4]]});
    let pair = analyze("data.correlation", v).unwrap();
    assert!((pair["pairs"][0]["spearman"].as_f64().unwrap() - 0.9486832980505138).abs() < 1e-12);
    let v = json!({"columns":["x","y"],"rows":[[1,2],[2,4],[3,6]]});
    let pca = analyze("data.pca", v).unwrap();
    assert!((pca["explained_variance"][0].as_f64().unwrap() - 5.).abs() < 1e-11);
    assert!((pca["explained_variance_ratio"][0].as_f64().unwrap() - 1.).abs() < 1e-11);
    assert!((pca["scores"][0][0].as_f64().unwrap() + 5_f64.sqrt()).abs() < 1e-11);
    let time = analyze(
        "data.time-series",
        json!({"columns":["x"],"rows":[[1],[2],[null],[9],[12]],"missing":"drop"}),
    )
    .unwrap();
    assert_eq!(time["adjacent_pairs"], 2);
    assert_eq!(time["first_difference_mean"], 2.);
}

#[test]
fn seeded_clustering_handles_duplicates_and_rejects_empty_partitions() {
    let mut v =
        json!({"columns":["x","y"],"rows":[[0,0],[0,0],[10,10],[10,10]],"seed":2027,"clusters":2});
    let a = analyze("data.kmeans", v.clone()).unwrap();
    let b = analyze("data.kmeans", v.clone()).unwrap();
    assert_eq!(a, b);
    assert_eq!(a["counts"], json!([2, 2]));
    assert_eq!(a["inertia"], 0.);
    v["clusters"] = json!(3);
    assert!(analyze("data.kmeans", v).is_err());
    let h = analyze(
        "data.hierarchical-clustering",
        json!({"columns":["x","y","z"],"rows":[[1,2,2],[2,4,1],[3,6,2]]}),
    )
    .unwrap();
    assert_eq!(h["merges"][0]["left"], 0);
    assert_eq!(h["merges"][0]["right"], 1);
    assert_eq!(h["merges"][1]["size"], 3);
}

#[test]
fn contingency_levels_keep_type_and_first_retained_appearance() {
    let data = json!({"columns":["a","b"],"missing":"drop",
        "rows":[[null,"ignored"],["1",2],[1,"2"],["1",2],["1","2"],[1,2],[1,2],[1,2]]});
    let chi = analyze("data.chi-square", data).unwrap();
    assert_eq!(chi["source_rows"], json!([2, 3, 4, 5, 6, 7, 8]));
    assert_eq!(chi["n"], 7);
    assert_eq!(chi["levels"], json!([["1", 1], [2, "2"]]));
    assert_eq!(chi["observed"], json!([[2, 1], [3, 1]]));
    assert_eq!(chi["df"], 1);
    assert!((chi["statistic"].as_f64().unwrap() - 7. / 120.).abs() < 1e-12);
}

#[test]
fn binary_model_and_independence_reference_values() {
    let mut v = json!({"columns":["x","y"],"rows":[[0,0],[0,0],[0,1],[1,0],[1,1],[1,1]]});
    let logistic = analyze("data.logistic-regression", v.clone()).unwrap();
    assert!((logistic["coefficient"].as_f64().unwrap() - 4_f64.ln()).abs() < 1e-9);
    let chi = analyze("data.chi-square", v.clone()).unwrap();
    assert!((chi["statistic"].as_f64().unwrap() - 2. / 3.).abs() < 1e-12);
    assert_eq!(chi["df"], 1);
    assert_eq!(chi["expected_below_5"], 4);
    v["rows"] = json!([[0, 0], [1, 0], [2, 1], [3, 1]]);
    assert!(analyze("data.logistic-regression", v).is_err());
}

#[test]
fn umap_reproduces_finite_coordinates_and_reports_disconnected_components() {
    let mut input = lookup("data.umap").unwrap().1.example();
    let a = analyze("data.umap", input.clone()).unwrap();
    let b = analyze("data.umap", input.clone()).unwrap();
    assert_eq!(a, b);
    assert_eq!(a["shape"], json!([20, 2]));
    assert_eq!(a["axes"], json!(["UMAP1", "UMAP2"]));
    let rows = a["embedding"].as_array().unwrap();
    assert_eq!(rows.len(), 20);
    for row in rows {
        assert_eq!(row.as_array().unwrap().len(), 2);
        assert!(
            row.as_array()
                .unwrap()
                .iter()
                .all(|v| v.as_f64().is_some_and(f64::is_finite))
        );
    }
    input["seed"] = json!(7);
    assert_ne!(
        a["embedding"],
        analyze("data.umap", input).unwrap()["embedding"]
    );
    let one = analyze(
        "data.umap",
        json!({"columns":["x"],"rows":[[0],[1],[2],[100],[101],[102]],
        "n_neighbors":2,"n_components":1,"seed":0}),
    )
    .unwrap();
    assert_eq!(one["shape"], json!([6, 1]));
    assert_eq!(one["connected_components"], 2);
    assert!(one["warning"].is_string());
}

#[test]
fn umap_rejects_ambiguous_options_and_degenerate_data_before_fitting() {
    let example = lookup("data.umap").unwrap().1.example();
    for (key, value) in [
        ("seed", json!(true)),
        ("seed", json!(-1)),
        ("seed", json!(2147483648_u64)),
        ("seed", Value::Null),
        ("n_neighbors", json!(1)),
        ("n_neighbors", json!(20)),
        ("n_components", json!(0)),
        ("n_components", json!(19)),
        ("n_components", json!(1.5)),
        ("plot", json!("jpg")),
        ("clusters", json!(2)),
        ("components", json!(2)),
        ("output_path", json!("plot.png")),
    ] {
        let mut request = example.clone();
        request[key] = value;
        assert!(Plan::parse("data.umap", request).is_err(), "{key}");
    }
    for invalid in [
        json!({"columns":["x"],"rows":[[1],[1],[1],[1]],"n_neighbors":2}),
        json!({"columns":["x"],"rows":[[1],[2],[3],[4]],"n_neighbors":2,"n_components":1,"plot":"svg"}),
        json!({"columns":["x"],"rows":[[1],[2],[null],[4]],"n_neighbors":2,"missing":"drop"}),
        json!({"columns":["x"],"rows":[[1],[2],[null],[4]],"n_neighbors":2}),
        json!({"columns":["x"],"rows":vec![vec![0];1537],"n_neighbors":2}),
    ] {
        assert!(Plan::parse("data.umap", invalid).is_err());
    }
}
