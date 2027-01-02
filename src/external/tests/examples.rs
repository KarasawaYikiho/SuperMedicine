//! Exercise the actual distributable directories, never a user's imported tools.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

const TOOLS: &[(&str, &str, &str, &str)] = &[
    (
        "python_data_analysis",
        "python",
        "python-data-analysis",
        "json",
    ),
    ("r_data_analysis", "r", "r-data-analysis", "txt"),
    ("r_template", "r", "r-template", "txt"),
    ("heatmap", "python", "heatmap", "png"),
    ("r_heatmap", "r", "r-heatmap", "png"),
    ("umap", "python", "umap", "json"),
    ("r_umap", "r", "r-umap", "json"),
];

struct Example {
    // Close SQLite handles before removing their directory on Windows.
    app: App,
    _root: TempDir,
    lang: &'static str,
    id: &'static str,
}

impl Example {
    fn import(i: usize) -> Self {
        let (dir, lang, id, _) = TOOLS[i];
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let lib = &app.library;
        lib.create_workspace("fixture", None).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("external-tools")
            .join(dir);
        let info = inspect(&source).unwrap();
        assert_eq!(info["manifest"]["id"], id);
        assert_eq!(info["manifest"]["language"], lang);
        assert!(!info.to_string().contains("说明已隐藏"));
        let digest = info["digest"].as_str().unwrap();
        import(lib, "fixture", &source, digest).unwrap();
        assert_eq!(show(lib, "fixture", lang, id).unwrap()["digest"], digest);
        Self {
            app,
            _root: root,
            lang,
            id,
        }
    }

    fn plan(&self, body: Value) -> Result<Value> {
        let request = serde_json::from_value(body).unwrap();
        prepare(&self.app, "fixture", self.lang, self.id, &request)
    }

    async fn run(&self, body: Value) -> Value {
        let plan = self.plan(body.clone()).unwrap();
        let approval = plan["approval"]
            .as_str()
            .expect("requested interpreter missing");
        let request = serde_json::from_value(body).unwrap();
        let started = Instant::now();
        let result = run(&self.app, "fixture", self.lang, self.id, &request, approval).await;
        eprintln!("{} ({:.2?})", self.id, started.elapsed());
        result.unwrap()
    }
}

fn output(value: &Value) -> Vec<u8> {
    assert_eq!(
        value["status"], "completed",
        "{}",
        value["dependency_status"]
    );
    let raw = STANDARD
        .decode(value["output"]["base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(value["output"]["bytes"], raw.len());
    raw
}

fn stdout(value: &Value) -> Value {
    assert_eq!(
        value["status"], "completed",
        "{}",
        value["dependency_status"]
    );
    serde_json::from_str(value["stdout"].as_str().unwrap()).unwrap()
}

#[test]
fn shipped_manifests_import_and_reject_incompatible_requests_without_execution() {
    for (i, &(_, _, id, fmt)) in TOOLS.iter().enumerate() {
        let tool = Example::import(i);
        let plan = tool.plan(json!({"output_format":fmt})).unwrap();
        assert_eq!(plan["dry_run"], true);
        assert_eq!(plan["tool_id"], id);
        assert_eq!(plan["timeout_seconds"], if id == "umap" { 180 } else { 30 });
        assert_eq!(
            tool.plan(json!({"check_dependencies":true})).unwrap()["timeout_seconds"],
            30
        );
        assert!(tool.plan(json!({"output_format":"csv"})).is_err(), "{id}");
        assert!(
            tool.plan(json!({"check_dependencies":true,"output_format":fmt}))
                .is_err()
        );
        if id.ends_with("umap") {
            for params in [
                json!({"n_neighbors":20}),
                json!({"n_components":19}),
                json!({"seed":-1}),
            ] {
                assert!(tool.plan(json!({"parameters":params})).is_err());
            }
            for image in ["png", "jpg", "svg"] {
                assert!(tool.plan(json!({"output_format":image})).is_ok());
                assert!(
                    tool.plan(json!({"parameters":{"n_components":1},"output_format":image}))
                        .is_err()
                );
            }
        }
    }
}

#[tokio::test]
async fn shipped_base_tools_check_and_analyze_real_csv_and_tsv_rows() {
    if std::env::var("SM_TEST_INTERPRETERS").as_deref() != Ok("1") {
        return;
    }
    let data = "group\tx\ty\nA\t1\t5\nB\t2\tNA\nA\t3\t9\nB\t4\t11\n";
    for (i, &(_, _, _, format)) in TOOLS.iter().take(3).enumerate() {
        let tool = Example::import(i);
        let deps = tool.run(json!({"check_dependencies":true})).await;
        assert_eq!(stdout(&deps), json!({"status":"ok","packages":[]}));
        let demo = tool.run(json!({})).await;
        assert_eq!(demo["status"], "completed", "{demo}");
        assert!(demo["stdout"].as_str().unwrap().contains(if i == 0 {
            "\"demo\": true"
        } else if i == 1 {
            "$demo"
        } else {
            "demo=true"
        }));
        let mut req = json!({"input_format":"tsv","input":data,"output_format":format});
        if i != 2 {
            req["parameters"] = json!({"tool_kind":"linear-regression","columns":"x,y"});
        }
        let result = tool.run(req).await;
        let bytes = output(&result);
        if i == 0 {
            let data: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(data["result"]["n"], 3);
            assert!((data["result"]["slope"].as_f64().unwrap() - 2.0).abs() < 1e-12);
            assert!((data["result"]["intercept"].as_f64().unwrap() - 3.0).abs() < 1e-12);
        } else {
            let text = String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
            if i == 1 {
                assert!(
                    text.contains("linear-regression")
                        && text.contains("coefficients")
                        && text.contains("r_squared"),
                    "{text}"
                );
                let coefficients = text
                    .lines()
                    .skip_while(|line| !line.contains("(Intercept)"))
                    .nth(1)
                    .unwrap();
                assert_eq!(
                    coefficients.split_whitespace().collect::<Vec<_>>(),
                    ["3", "2"]
                );
            } else {
                assert!(
                    text.contains(
                        "rows=4\ncolumns=3\nmissing=1\ncolumn\tmissing\ngroup\t0\nx\t0\ny\t1"
                    ),
                    "{text}"
                );
                let chinese = tool
                    .run(json!({"input":"样本,读数\nA,NA\nB,\nC,3\n"}))
                    .await;
                assert!(
                    chinese["stdout"].as_str().unwrap().contains("读数\t2"),
                    "{chinese}"
                );
            }
        }
        for bad in ["a,a\n1,2\n", "a,b\n1,2,3\n"] {
            assert_eq!(tool.run(json!({"input":bad})).await["status"], "failed");
        }
    }
}

#[tokio::test]
async fn shipped_plots_probe_and_render_or_report_unavailable_packages() {
    let mode = match std::env::var("SM_TEST_PLOTS") {
        Err(std::env::VarError::NotPresent) => return,
        Ok(mode) if mode == "0" => return,
        Ok(mode) if matches!(mode.as_str(), "1" | "missing" | "unusable") => mode,
        _ => panic!("SM_TEST_PLOTS must be 0, 1, missing or unusable"),
    };
    // Keep each interpreter serial. Only the independent Python and R
    // subprocesses overlap, never the install or damage stages in plot-check.
    let (mut python, mut r) = (Vec::new(), Vec::new());
    for (i, &(_, language, ..)) in TOOLS.iter().enumerate().skip(3) {
        match language {
            "python" => python.push(i),
            "r" => r.push(i),
            _ => panic!("unexpected plotting runtime: {language}"),
        }
    }
    // Join both tasks before propagating either panic so that the other
    // interpreter finishes and releases its private temporary directories.
    let (python, r) = tokio::join!(
        tokio::spawn(check_plots(python, mode.clone())),
        tokio::spawn(check_plots(r, mode)),
    );
    python.expect("Python plotting checks failed");
    r.expect("R plotting checks failed");
}

async fn check_plots(tools: Vec<usize>, mode: String) {
    for i in tools {
        let tool = Example::import(i);
        let plan = tool.plan(json!({"check_dependencies":true})).unwrap();
        let declared = &plan["dependencies"];
        assert!(!declared.as_array().unwrap().is_empty());
        let deps = tool.run(json!({"check_dependencies":true})).await;
        if mode != "1" {
            // The empty runtimes have none of the declared packages. In the
            // damaged copies a package is discoverable but its API cannot load.
            let (key, packages, hint) = if mode == "missing" {
                ("missing_dependencies", declared.clone(), "补齐")
            } else {
                let broken = match tool.id {
                    "heatmap" => "seaborn",
                    "umap" => "umap-learn",
                    _ => "readr",
                };
                ("unusable_dependencies", json!([broken]), "兼容性")
            };
            for result in [deps, tool.run(json!({"output_format":"png"})).await] {
                assert_eq!(result["status"], "failed", "{}", tool.id);
                assert_eq!(result["exit_code"], 2);
                assert_eq!(result["dependency_status"], mode, "{}", tool.id);
                assert_eq!(result[key], packages, "{}", tool.id);
                let message = result["dependency_message"].as_str().unwrap();
                assert!(message.contains(hint));
                for package in packages.as_array().unwrap() {
                    assert!(message.contains(package.as_str().unwrap()));
                }
                for private in ["stdout", "stderr", "output", "error"] {
                    assert!(result.get(private).is_none());
                }
            }
            continue;
        }
        assert_eq!(deps["dependency_status"], "check_completed", "{}", tool.id);
        assert_eq!(stdout(&deps), json!({"status":"ok","packages":declared}));
        let request = if i < 5 {
            json!({"input":"left,right,tag\n1,3,A\n2,4,B\n5,7,C\n","output_format":"png"})
        } else {
            json!({"parameters":{"n_neighbors":5,"n_components":2,"seed":17},"output_format":"png"})
        };
        let result = tool.run(request).await;
        let summary = stdout(&result);
        assert_eq!(summary["demo"], i >= 5);
        assert_eq!(
            summary["shape"],
            if i < 5 { json!([3, 2]) } else { json!([20, 2]) }
        );
        assert!(output(&result).starts_with(b"\x89PNG\r\n\x1a\n"));
        if i >= 5 {
            let data = tool.run(json!({"output_format":"json"})).await;
            let coordinates: Value = serde_json::from_slice(&output(&data)).unwrap();
            let rows = if i == 5 {
                coordinates
                    .as_object()
                    .unwrap()
                    .values()
                    .collect::<Vec<_>>()
            } else {
                coordinates.as_array().unwrap().iter().collect()
            };
            assert_eq!(rows.len(), 20);
            assert!(
                rows.iter()
                    .all(|row| row["UMAP1"].is_number() && row["UMAP2"].is_number())
            );
        }
    }
}
