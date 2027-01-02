use super::*;

#[test]
fn every_extracted_entrypoint_must_report_the_exact_package_version() {
    let release = Release::names("0.7.0", "1".repeat(40), true);
    assert!(archive::matches_version(
        b"SuperMedicineGUI 0.7.0-beta.0\r\n",
        &release.version
    ));
    for invalid in [
        "supermedicine 0.7.0",
        "supermedicine 0.7.0-beta.01",
        "supermedicine 0.6.9-beta.0",
        "supermedicine 0.7.0-beta.0\nwarning",
        "0.7.0-beta.0",
        "",
    ] {
        assert!(!archive::matches_version(
            invalid.as_bytes(),
            &release.version
        ));
    }
}

#[test]
fn historical_beta_names_do_not_follow_cargo_suffixes() {
    let r = Release::names("0.6.3", "1".repeat(40), true);
    assert_eq!(r.tag, "Beta0.6.3");
    assert_eq!(r.title, "Beta 0.6.3");
    assert_eq!(r.archive, "SuperMedicine.Beta0.6.3.zip");
    assert_eq!(r.folder, "SuperMedicine v0.6.3b0");
    assert_eq!(
        archive::declaration("abcd", &r),
        "abcd  SuperMedicine.Beta0.6.3.zip\n"
    );
    assert!(tag_order("Beta0.6.9") < tag_order("Beta0.6.10"));
    for invalid in [
        "Beta0.06.1",
        "Beta0.6.1b0",
        "Beta0.6.1\n",
        "Beta0.6.1+",
        "Beta0.6",
        "Beta0.6.1.0",
        "v0.6.1",
    ] {
        assert!(tag_order(invalid).is_none());
    }
}
#[test]
fn notes_are_bound_to_one_nonempty_section() {
    let log = "## [Beta1.0.2]\r\n\r\n### 新版\r\n\r\n- 已改进\r\n## [Beta1.0.1]\r\n- 旧版";
    assert_eq!(section(log, "Beta1.0.2").unwrap(), "### 新版\n\n- 已改进");
    assert!(section(&log.repeat(2).replace("旧版##", "旧版\n##"), "Beta1.0.2").is_err());
    assert!(section("## [Beta1.0.2]\n\n## [Beta1.0.3]\nmore", "Beta1.0.2").is_err());
    assert!(section(log, "Beta1.0").is_err());
}
#[test]
fn release_links_keep_unicode_headings_and_external_urls() {
    let body = "[终端](docs/examples/README.md#终端阅读论文) [备份](docs/INSTALL.md#backup) [站外](https://example.org/a#b)";
    let linked = release_links(body, "https://example.org/blob/Beta1.2.3").unwrap();
    assert_eq!(
        linked,
        "[终端](https://example.org/blob/Beta1.2.3/docs/examples/README.md#终端阅读论文) [备份](https://example.org/blob/Beta1.2.3/docs/INSTALL.md#backup) [站外](https://example.org/a#b)"
    );
}
#[test]
fn only_reviewed_resources_can_be_shipped() {
    for path in [
        "README.md",
        "docs/guides/INSTALL.md",
        "assets/logo.ico",
        "external-tools/README.md",
        "external-tools/umap/runner.py",
        "external-tools/r_template/runner.R",
        "adapters/opencode/plugin.json",
    ] {
        assert!(archive::allowed(path), "{path}");
    }
    for path in [
        "../README.md",
        "docs/../path.md",
        "docs/a\\b.md",
        "docs/secret.md:ads",
        "docs/NUL.md",
        "docs/com1/guide.md",
        "external-tools/Lpt4/tool.yaml",
        "docs//t.md",
        "docs/.local/secret.md",
        "adapters/host.py",
        "external-tools/custom.py",
        "external-tools/umap/tmp/runner.py",
        "Temp/debug.md",
        "workspaces/a/t.txt",
        "assets/test.exe",
    ] {
        assert!(!archive::allowed(path), "{path}");
    }
}
#[test]
fn validate_pe_class_and_subsystem_before_unpacking() {
    let mut data = vec![0; 512];
    assert!(archive::check_pe(&data, 2).is_err());
    data[0..2].copy_from_slice(b"MZ");
    data[60..64].copy_from_slice(&128u32.to_le_bytes());
    data[128..134].copy_from_slice(b"PE\0\0\x64\x86");
    data[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
    data[220..222].copy_from_slice(&3u16.to_le_bytes());
    assert!(archive::check_pe(&data, 3).is_ok());
    assert!(archive::check_pe(&data, 2).is_err());
    data[60..64].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(archive::check_pe(&data, 3).is_err());
}
