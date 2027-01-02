//! Opt-in native interpreter gate. These are imported user-script fixtures
//! only; the host neither implements application features in Python/R nor
//! downloads dependencies. The fixtures use standard libraries exclusively.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

const PYTHON: &str = r#"import csv, os, sys
from pathlib import Path
assert sys.flags.isolated and sys.flags.dont_write_bytecode and sys.flags.utf8_mode
assert "SM_LLM_API_KEY" not in os.environ
assert Path.home().resolve() == Path.cwd().resolve()
args = sys.argv[1:]
if args == ["--check-deps"]:
    assert not Path("input.tsv").exists()
    print("verified")
else:
    assert args == ["--input", "input.tsv", "--output", "output.txt", "--count", "2", "--label", "two rows"]
    with open(args[1], encoding="utf-8", newline="") as data:
        rows = list(csv.DictReader(data, delimiter="\t"))
    value = sum(int(row["score"]) for row in rows) * int(args[5])
    Path(args[3]).write_bytes(str(value).encode("ascii"))
    print("summed")
"#;

const R: &str = r#"args <- commandArgs(trailingOnly=TRUE)
stopifnot(!nzchar(Sys.getenv("SM_LLM_API_KEY")))
stopifnot(normalizePath(Sys.getenv("R_USER")) == normalizePath(getwd()))
if (identical(args, "--check-deps")) {
    stopifnot(!file.exists("input.tsv"))
    cat("verified\n")
} else {
    stopifnot(identical(args, c("--input", "input.tsv", "--output", "output.txt", "--count", "2", "--label", "two rows")))
    data <- read.delim(args[2], stringsAsFactors=FALSE)
    result <- sum(data$score) * as.integer(args[6])
    writeBin(charToRaw(as.character(result)), args[4])
    cat("summed\n")
}
"#;

fn enabled(language: &str) -> bool {
    if std::env::var_os("SM_TEST_INTERPRETERS").as_deref() != Some(std::ffi::OsStr::new("1")) {
        return false;
    }
    assert!(
        process::runtime(language).is_some(),
        "SM_TEST_INTERPRETERS=1 requires {} on PATH",
        if language == "python" {
            "Python 3"
        } else {
            "Rscript"
        }
    );
    true
}

#[tokio::test]
async fn imported_python_round_trip() {
    if enabled("python") {
        round_trip("python", "runner.py", PYTHON).await;
    }
}

#[tokio::test]
async fn imported_r_round_trip() {
    if enabled("r") {
        round_trip("r", "runner.R", R).await;
    }
}

async fn round_trip(language: &str, runner: &str, script: &str) {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let lib = &app.library;
    lib.create_workspace("demo", None).unwrap();
    let source = root.path().join("synthetic input");
    fs::create_dir(&source).unwrap();
    let manifest = YAML
        .replace("language: python", &format!("language: {language}"))
        .replace("runner.py", runner)
        .replace("optional-library", "")
        .replace("path:json", "path:txt");
    fs::write(source.join("tool.yaml"), manifest).unwrap();
    fs::write(source.join(runner), script).unwrap();
    let inspected = inspect(&source).unwrap();
    assert_eq!(inspected["manifest"]["language"], language);
    let digest = inspected["digest"].as_str().unwrap();
    assert_eq!(
        import(lib, "demo", &source, digest).unwrap()["status"],
        "imported"
    );
    let request: Invocation = serde_json::from_value(json!({
        "input":"score\tgroup\n2\tA\n5\tB\n","input_format":"tsv","output_format":"txt",
        "parameters":{"count":2,"label":"two rows"}
    }))
    .unwrap();
    let plan = prepare(&app, "demo", language, "chart", &request).unwrap();
    assert_eq!(plan["dry_run"], true);
    assert_eq!(plan["dependency_status"], "none_declared");
    assert_eq!(plan["digest"], digest);
    let approval = plan["approval"]
        .as_str()
        .expect("the requested interpreter must be available");
    let check = Invocation {
        check_dependencies: true,
        ..Default::default()
    };
    assert!(
        run(&app, "demo", language, "chart", &check, approval)
            .await
            .is_err()
    );
    let probe = prepare(&app, "demo", language, "chart", &check).unwrap();
    let checked = run(
        &app,
        "demo",
        language,
        "chart",
        &check,
        probe["approval"].as_str().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(checked["dependency_status"], "check_completed", "{checked}");
    assert_eq!(checked["stdout"].as_str().unwrap().trim(), "verified");

    // The approved copy must be independent of the source directory.
    fs::write(
        source.join(runner),
        b"this is no longer the selected script",
    )
    .unwrap();
    let result = run(&app, "demo", language, "chart", &request, approval)
        .await
        .unwrap();
    assert_eq!(result["status"], "completed", "{result}");
    assert_eq!(result["digest"], digest);
    assert_eq!(result["stdout"].as_str().unwrap().trim(), "summed");
    assert_eq!(result["output"]["format"], "txt");
    assert_eq!(
        STANDARD
            .decode(result["output"]["base64"].as_str().unwrap())
            .unwrap(),
        b"14"
    );
    assert!(!source.join("output.txt").exists());
    assert!(!source.join("input.tsv").exists());

    let expected = Expected {
        digest,
        revision: plan["revision"].as_str().unwrap(),
    };
    assert!(
        remove(
            lib,
            "demo",
            language,
            "chart",
            Expected {
                digest: "wrong",
                ..expected
            }
        )
        .is_err()
    );
    assert_eq!(
        remove(lib, "demo", language, "chart", expected).unwrap()["status"],
        "removed"
    );
    assert_eq!(list(lib, "demo").unwrap()["tools"], json!([]));
    assert!(
        run(&app, "demo", language, "chart", &request, approval)
            .await
            .is_err()
    );
    assert!(source.join(runner).exists());
    let events = lib
        .transaction(Some("demo"), false, |tx| {
            let mut query = tx.prepare(
                "SELECT event FROM external_tool_events WHERE workspace='demo' ORDER BY seq",
            )?;
            Ok(query
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(
        events,
        [
            "imported",
            "prepared",
            "denied",
            "prepared",
            "started",
            "completed",
            "started",
            "completed",
            "removed"
        ]
    );
}
