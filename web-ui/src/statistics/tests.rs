use super::data::{LIMIT, Method, Table};
use serde_json::{Value, json};

fn table(text: &str, header: bool) -> Table {
    Table::read(text, "auto", header).unwrap()
}
fn request(text: &str, action: &str, cols: Option<&[usize]>) -> Result<Value, String> {
    table(text, false).request(Method::get(action), cols, json!({}))
}

#[test]
fn quoted_fields_keep_source_lines_and_duplicate_headers() {
    let t = table(
        "\u{feff}\"编号\",\"身高, cm\",身高,身高\r\n\"A\"\"1\",172,1,2\r\n\"B\r\n2\",163,3,4\r\n",
        true,
    );
    assert_eq!(t.lines, [2, 3]);
    assert_eq!(t.rows[0][0], "A\"1");
    assert_eq!(t.rows[1][0], "B\n2");
    assert_eq!(t.name(1), "第 2 列 · 身高, cm");
    let data = t
        .request(Method::get("stats.regression"), Some(&[3, 2]), Value::Null)
        .unwrap();
    assert_eq!(
        data,
        json!({"action":"stats.regression","x":[2.,4.],"y":[1.,3.]})
    );

    let t = table(
        "备注\t时间\t事件\n\"包含\t制表符\"\t3\t0\nSmith, A\t4\t1",
        true,
    );
    assert_eq!(t.separator, "制表符");
    assert_eq!(
        t.request(Method::get("r.survival.km"), Some(&[1, 2]), Value::Null)
            .unwrap(),
        json!({"action":"r.survival.km","times":[3.,4.],"events":[0,1]})
    );
}

#[test]
fn match_unique_named_roles_only() {
    for (action, names, expected) in [
        ("stats.regression", "Y,x,编号", vec![Some(1), Some(0)]),
        ("stats.regression", "年龄,体重", vec![None, None]),
        (
            "r.survival.logrank",
            "Group,Event,Time",
            vec![Some(2), Some(1), Some(0)],
        ),
        ("r.survival.cox", "事件,时间,年龄,事件", vec![Some(1), None]),
    ] {
        let m = Method::get(action);
        let t = table(names, true);
        assert_eq!(
            (0..m.roles.len())
                .map(|i| m.suggest(&t, i))
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn no_implicit_header_or_missing_value_conversion() {
    let data = "X,备注,Y\n1,\"两\n行\",2\n3,ok,";
    assert!(table(data, false).likely_header());
    assert!(
        request(data, "stats.descriptive", Some(&[0]))
            .unwrap_err()
            .contains("第 1 行、第 1 列")
    );
    let t = table(data, true);
    assert!(
        t.request(Method::get("stats.regression"), Some(&[0, 2]), Value::Null)
            .unwrap_err()
            .contains("第 4 行、第 3 列为空")
    );
    assert_eq!(
        t.request(Method::get("stats.descriptive"), Some(&[0]), Value::Null)
            .unwrap()["data"],
        json!([1., 3.])
    );
    for bad in [
        "\"abc,2",
        "1,2\"3",
        "\"1\"2,3",
        "\"1\",\"2\" \"3\"",
        "1,2\n3\t,4",
        "123\0",
    ] {
        assert!(Table::read(bad, "auto", false).is_err(), "{bad:?}");
    }
    for bad in ["1,2\n3", "1,2\n3,4,5", "1,2\n\n3,4"] {
        assert!(
            request(bad, "stats.regression", Some(&[0, 1]))
                .unwrap_err()
                .contains("第 2 行的列数不一致")
        );
    }
    assert!(request("1\n\n", "stats.descriptive", None).is_err());
    assert!(Table::read(&"1".repeat(LIMIT + 1), ",", false).is_err());
}

#[test]
fn reject_nonfinite_underflow_and_inexact_large_integer() {
    for bad in [
        "NA",
        "NaN",
        "1e999",
        "0x10",
        "1e51",
        "1e-999",
        "9007199254740993",
        "9007199254740993.0",
        "-009007199254740993.000",
        "9.007199254740993e15",
        "+90071992547409930E-1",
        "Infinity",
        "\"\"",
    ] {
        assert!(
            request(bad, "stats.descriptive", None)
                .unwrap_err()
                .contains("第 1 行、第 1 列"),
            "{bad}"
        );
    }
    assert_eq!(
        request("-3   .4 +5e-3 10000000000000002", "stats.descriptive", None).unwrap()["data"],
        json!([-3., 0.4, 0.005, 10000000000000002.])
    );
    assert_eq!(
        request(
            "1.0000000000000002e16 -9007199254740992.00 1e50",
            "stats.descriptive",
            None
        )
        .unwrap()["data"],
        json!([10000000000000002., -9007199254740992., 1e50])
    );
}

#[test]
fn groups_support_unequal_sizes_and_selected_column_order() {
    let data = "1, 2, 3\n4, 5";
    assert_eq!(
        request(data, "stats.ttest", None).unwrap(),
        json!({"action":"stats.ttest","group1":[1.,2.,3.],"group2":[4.,5.]})
    );
    assert_eq!(
        request(data, "stats.anova", None).unwrap()["groups"],
        json!([[1., 2., 3.], [4., 5.]])
    );
    assert!(request("1\n2", "stats.ttest", None).is_err());
    let data = "1,2,3\n4,5,6";
    assert_eq!(
        request(data, "stats.ttest", Some(&[2, 0])).unwrap()["group1"],
        json!([3., 6.])
    );
    assert_eq!(
        request(data, "stats.anova", Some(&[1, 0, 2])).unwrap()["groups"],
        json!([[2., 5.], [1., 4.], [3., 6.]])
    );
    assert!(request(data, "stats.anova", Some(&[1])).is_err());
    for bad in [
        Some(&[0, 0][..]),
        Some(&[0, 3]),
        Some(&[1]),
        Some(&[]),
        None,
    ] {
        assert!(request(data, "stats.regression", bad).is_err());
    }
}

#[test]
fn survival_pairs_rows_and_checks_binary_groups_and_events() {
    let data = "1,3,6,1,5\n0,4,7,0,6\n1,5,8,0,7";
    assert_eq!(
        request(data, "r.survival.logrank", Some(&[2, 0, 3])).unwrap(),
        json!({
            "action":"r.survival.logrank","times1":[7.,8.],"events1":[0,1],"times2":[6.],"events2":[1]
        })
    );
    assert_eq!(
        request(data, "r.survival.cox", Some(&[2, 0, 4, 1])).unwrap()["covariates"],
        json!([[5., 6., 7.], [3., 4., 5.]])
    );
    for bad in ["-1,1", "1,2", "1,0.99999999999999999"] {
        assert!(request(bad, "r.survival.km", Some(&[0, 1])).is_err());
    }
    for bad in ["1,1,0", "1,1,2"] {
        assert!(request(bad, "r.survival.logrank", Some(&[0, 1, 2])).is_err())
    }
    assert!(request("1,0,3\n4,0,5", "r.survival.cox", Some(&[0, 1, 2])).is_err());
}

#[test]
fn chart_value_gaps_preserve_positions_and_never_become_zero() {
    let t = table("x,A,B\n1,0,NA\n2,,null\n3,na,6\n4,4,NULL", true);
    for kind in ["line", "scatter", "bar", "heatmap"] {
        let req = t
            .request(Method::get(kind), Some(&[0, 1, 2]), json!({}))
            .unwrap();
        let params = &req["params"];
        assert_eq!(params["series"][0]["values"], json!([0., null, null, 4.]));
        assert_eq!(params["series"][1]["values"], json!([null, null, 6., null]));
        if matches!(kind, "bar" | "heatmap") {
            assert_eq!(params["labels"], json!(["1", "2", "3", "4"]));
        } else {
            assert_eq!(params["x"], json!([1., 2., 3., 4.]));
        }
    }
    assert!(
        t.request(Method::get("stats.regression"), Some(&[0, 1]), json!({}))
            .is_err()
    );
    for raw in ["1,NA\n2,null", "NA,1\n2,3", "1,0\n2,NaN", "1,0\n2,1e-999"] {
        assert!(request(raw, "line", Some(&[0, 1])).is_err(), "{raw}");
    }
}

#[test]
fn chart_uses_only_selected_series_and_never_reorders_observations() {
    let t = table("标签,编号,观测\n甲,1,2\n乙,3,4", true);
    for kind in ["bar", "heatmap"] {
        let payload = t
            .request(Method::get(kind), Some(&[0, 2]), json!({"formats":["svg"]}))
            .unwrap();
        assert_eq!(
            payload,
            json!({"action":"figure.workflow","params":{"kind":kind,"formats":["svg"],"labels":["甲","乙"],"series":[{"name":"观测","values":[2.,4.]}]}})
        );
    }
    assert!(request("2,2\n1,4", "line", Some(&[0, 1])).is_err());
    assert_eq!(
        request("2,2\n1,4", "scatter", Some(&[0, 1])).unwrap()["params"]["x"],
        json!([2., 1.])
    );
    assert!(request("1,1e-51", "scatter", Some(&[0, 1])).is_err());
}
#[test]
fn csv_keeps_the_final_censor_only_time_and_risk_set() {
    let report = json!({"action":"r.survival.km","output":{
        "total_subjects":3,"total_events":1,"median_survival":null,
        "time_points":[
            {"time":1,"at_risk":3,"events":1,"censored":0,"survival_prob":2./3.},
            {"time":4,"at_risk":2,"events":0,"censored":2,"survival_prob":2./3.}
        ]
    }});
    let t = table(&super::results::csv(&report), true);
    assert_eq!(t.rows.len(), 2);
    for (name, expected) in [("时间", "4"), ("在险", "2"), ("事件", "0"), ("删失", "2")] {
        let col = t
            .names
            .as_ref()
            .unwrap()
            .iter()
            .position(|s| s == name)
            .unwrap();
        assert_eq!(t.rows[1][col], expected);
    }
}

#[test]
fn exported_statistics_csv_reimports_large_exact_values_as_numbers() {
    for expected in [1_000_000_000_000_000_128_f64, -2_f64.powi(64), 1e50] {
        let report = json!({"action":"stats.descriptive","output":{"mean":expected}});
        let csv = super::results::csv(&report);
        let t = table(&csv, true);
        let request = t
            .request(Method::get("stats.descriptive"), Some(&[2]), Value::Null)
            .unwrap();
        assert_eq!(request["data"][0].as_f64(), Some(expected));
    }
}

#[test]
fn csv_includes_all_rows_at_full_precision_and_no_raw_inputs() {
    let probability = 0.01234567890123456;
    let report = json!({
        "action":"r.survival.km","output":{
            "median_survival":null,"total_subjects":700,"total_events":501,"raw":"private",
            "time_points":(1..=501).map(|i|json!({
                "time":i,"at_risk":701-i,"events":1,"censored":0,"survival_prob":probability,
                "confidence_lower":0,"confidence_upper":1
            })).collect::<Vec<_>>()
        }
    });
    let csv = super::results::csv(&report);
    assert!(csv.starts_with('\u{feff}'));
    assert!(!csv.contains("private"));
    let t = table(&csv, true);
    let col = |name: &str| {
        t.names
            .as_ref()
            .unwrap()
            .iter()
            .position(|s| s == name)
            .unwrap()
    };
    assert_eq!(t.rows.len(), 501);
    assert_eq!(t.rows.last().unwrap()[col("时间")], "501");
    assert_eq!(
        t.rows[0][col("生存率")].parse::<f64>().unwrap(),
        probability
    );
    assert_eq!(t.rows[0][col("中位生存时间")], "无法估计");

    let source = table("time,event,\"=SUM(1,2) \"\"a\"\"\"\n1,1,7", true);
    let cox = json!({"action":"r.survival.cox","columns":["time","event",source.name(2)],"output":{
        "coefficients":[-0.1],"standard_errors":[0.2],"hazard_ratios":[0.9],"confidence_intervals":[[0.5,1.1]],"p_values":[0.7]
    }});
    let csv = super::results::csv(&cox);
    assert_eq!(table(&csv, true).rows[0][2], "第 3 列 · =SUM(1,2) \"a\"");
}

#[test]
fn every_example_builds_a_request_without_extra_data() {
    for action in [
        "stats.descriptive",
        "stats.ttest",
        "stats.anova",
        "stats.regression",
        "r.survival.km",
        "r.survival.logrank",
        "r.survival.cox",
        "line",
        "scatter",
        "bar",
        "heatmap",
    ] {
        let method = Method::get(action);
        let t = table(method.example, false);
        let selected = (!method.grouped()).then(|| (0..t.width).collect::<Vec<_>>());
        let request = t
            .request(method, selected.as_deref(), json!({"formats":["svg"]}))
            .unwrap();
        assert_eq!(
            request["action"],
            if method.plot() {
                "figure.workflow"
            } else {
                action
            }
        );
    }
}
