use super::*;
#[test]
fn installation_mode_uses_fixed_display_names_and_never_echoes_unknown_values() {
    assert!(installation_mode(&json!({"mode":"portable"})).contains("便携"));
    assert!(installation_mode(&json!({"mode":"installed_cli"})).contains("命令行"));
    assert!(installation_mode(&json!({"mode":"installed_desktop"})).contains("完整安装"));
    assert!(!installation_mode(&json!({"mode":"private-path"})).contains("private-path"));
}
#[test]
fn late_reads_cannot_complete_a_new_refresh() {
    let gate = Gate::new();
    let old = gate.start().unwrap();
    assert!(gate.start().is_none());
    gate.invalidate();
    let fresh = gate.start().unwrap();
    assert!(!gate.finish(old));
    assert!(gate.start().is_none());
    assert!(gate.finish(fresh));
    assert!(!gate.finish(fresh));
    assert!(gate.start().is_some());
}
#[test]
fn integer_byte_capacity_roundtrips_and_rejects_invalid_inputs() {
    for bytes in [1024_u64, 1025, 100_000, 1 << 30, (1 << 40) - 1, 1 << 40] {
        assert_eq!(
            parse_limit(&(bytes as f64 / GIB as f64).to_string()),
            Ok(bytes)
        );
    }
    for raw in ["", "NaN", "-1", "0", "1e999", "1024.1", "0.0000001"] {
        assert_eq!(parse_limit(raw), Err(CAPACITY))
    }
    for invalid in [json!({}), json!({"application_log":{"max_total_bytes":1}})] {
        assert!(limit(&invalid).is_err());
    }
}
