use super::*;

fn article() -> Value {
    json!({"source_id":"paper","sources":{"paper":{
        "authors":["Jane P Doe","Alex Lee"],"title":"Review","journal":"Journal",
        "year":"2025","volume":"12","issue":"3","pages":"8-11","doi":"10.1234/abc"}}})
}

#[test]
fn journal_and_book_formatting_have_distinct_contracts() {
    let ama = execute("standard.citation.ama", article()).unwrap();
    assert_eq!(
        ama["output"]["citation"],
        "Doe JP, Lee A. Review. Journal. 2025;12(3):8-11. doi:10.1234/abc"
    );
    let vancouver = execute("standard.citation.vancouver", article()).unwrap();
    assert_eq!(
        vancouver["output"]["citation"],
        "Doe JP, Lee A. Review. Journal. 2025;12(3):8-11."
    );
    let book=execute("standard.citation.ama",json!({"source_id":"b","sources":{"b":{
        "reference":{"type":"book","title":"Book","authors":["孙明"],"year":2024,"edition":"2","publisher":"P"},
        "confidence":0.4}}})).unwrap();
    assert_eq!(book["output"]["citation"], "孙明. Book. 2 ed. P; 2024.");
    assert_eq!(book["output"]["status"], "warning");
    assert_eq!(book["metadata"]["requires_human_review"], true);
}

#[test]
fn journal_conventions_normalize_author_order_punctuation_and_doi_prefixes() {
    let mut data = article();
    data["sources"]["paper"]["authors"] = json!([
        "Doe, Jane P",
        "Jean-Paul Lee",
        "Kim",
        "Hai Wu",
        "Sam Allen",
        "Li",
        "Zhang"
    ]);
    data["sources"]["paper"]["title"] = json!("Review?");
    data["sources"]["paper"]["journal"] = json!("Journal.");
    data["sources"]["paper"]["doi"] = json!("https://doi.org/10.1234/XYZ");
    let ama = execute("standard.citation.ama", data.clone()).unwrap();
    assert_eq!(
        ama["output"]["citation"],
        "Doe JP, Lee JP, Kim, et al. Review? Journal. 2025;12(3):8-11. doi:10.1234/XYZ"
    );
    let van = execute("standard.citation.vancouver", data.clone()).unwrap();
    assert_eq!(
        van["output"]["citation"],
        "Doe JP, Lee JP, Kim, Wu H, Allen S, Li, et al. Review? Journal. 2025;12(3):8-11."
    );
    data["sources"]["paper"]["doi"] = json!("https://example.invalid/");
    assert!(validate("standard.citation.ama", &data).is_err());
    assert!(execute("standard.citation.ama", data).is_err());
}

#[test]
fn unrelated_english_substrings_are_not_claims_or_checklist_hits() {
    let report = execute(
        "standard.prisma",
        json!({"text":"A brisk walk. The claim was noted."}),
    )
    .unwrap();
    let out = &report["output"];
    assert_eq!(out["claim_audit_summary"]["citation_required_claims"], 0);
    assert_eq!(out["details"][3]["found"], false);
    let report = execute(
        "standard.prisma",
        json!({"text":"The study aims to measure risks."}),
    )
    .unwrap();
    assert_eq!(report["output"]["details"][3]["found"], true);
    assert_eq!(
        report["output"]["claim_audit_summary"]["citation_required_claims"],
        1
    );
}

#[test]
fn no_fabricated_source_or_confidence() {
    for (field, value) in [
        ("confidence", json!(true)),
        ("confidence", json!(-0.1)),
        ("confidence", json!(1.01)),
        ("year", json!(2025.9)),
        ("year", json!(0)),
        ("year", json!("10000")),
        ("valid", json!(false)),
        ("valid", json!("true")),
        ("source_id", json!("another")),
        ("authors", json!([])),
        ("journal", json!(" ")),
        ("volume", json!(" ")),
    ] {
        let mut item = article();
        item["sources"]["paper"][field] = value;
        assert!(execute("standard.citation.ama", item).is_err(), "{field}");
    }
    assert!(execute("standard.citation.ama", json!({"sources":{}})).is_err());
    assert!(execute("standard.unknown", json!({})).is_err());
}

#[test]
fn checklist_identity_sentence_boundaries_and_acronyms() {
    for (name, year, count) in [
        ("consort", "2010", 23),
        ("strobe", "2007", 22),
        ("prisma", "2020", 27),
        ("stard", "2015", 27),
    ] {
        let report = execute(&format!("standard.{name}"),json!({
            "text":"方法。Mortality was 3.2%. This may need review. The authors reported their work."
        })).unwrap();
        let output = &report["output"];
        assert_eq!(output["total_items"], count);
        assert_eq!(output["version"], year);
        assert_eq!(output["claim_audit_summary"]["blocked_claims"], 1);
        assert_eq!(output["citation_errors"][0]["claim"], "Mortality was 3.2%");
        if name == "consort" {
            assert_eq!(output["found_items"], 0);
        }
        if name == "prisma" {
            assert_eq!(output["details"][10]["found"], false);
        }
    }
}

#[test]
fn supplied_ledger_preserves_explicit_sources_and_exposes_unreviewed_claims() {
    let report = execute(
        "standard.prisma",
        json!({
            "text":"系统综述与风险评估",
            "claims":[
                {"text":"死亡风险","source_id":"src","claim_id":"first","location":"page 1"},
                {"text":"诊断敏感度","source_id":"weak"},
                {"text":"治疗效果","source_id":"bad"},
                {"text":"局限性","claim_type":"limitation"}
            ],
            "sources":{
                "src":{"reference":"Original","location":"p. 3","source_type":"uploaded_pdf"},
                "weak":{"reference":"Other","confidence":0.4},
                "bad":{"reference":"Retracted","valid":false}
            }
        }),
    )
    .unwrap();
    let out = &report["output"];
    assert_eq!(
        out["claim_annotations"][0]["source_provenance"]["location"],
        "p. 3"
    );
    assert_eq!(out["claim_audit_summary"]["linked_claims"], 1);
    assert_eq!(out["claim_audit_summary"]["needs_human_review_claims"], 1);
    assert_eq!(out["claim_audit_summary"]["blocked_claims"], 1);
    assert_eq!(out["claim_audit_summary"]["gate_status"], "blocked");
    assert_eq!(
        out["claim_audit_summary"]["network_lookup_performed"],
        false
    );
}
