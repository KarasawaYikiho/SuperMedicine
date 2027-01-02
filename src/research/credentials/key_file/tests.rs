use super::*;
use crate::research::{ProviderEdit, Research, harness::connect};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn a_new_independent_file_reopens_a_protected_profile_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let data = home.join("data");
    fs::create_dir(&data).unwrap();
    let path = home.join("model.key");
    let app = Research::isolated(&data).unwrap();
    assert!(!Store::configured(&data).available());
    app.create_model_key_file(&path).unwrap();
    let meta = stat(&path).unwrap();
    assert!(private_file(&meta) && meta.st_size == 32);
    let open = || {
        Research::open_with(&data, Default::default(), |root| {
            load(root, &path).unwrap_or(Store::Unavailable)
        })
        .unwrap()
    };
    let protected = open();
    let secret = "synthetic-provider-key";
    protected
        .save_provider(ProviderEdit {
            provider: "remote".into(),
            model: "demo".into(),
            api_format: "openai".into(),
            base_url: "https://example.invalid/v1".into(),
            api_key: Some(secret.into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(app.create_model_key_file(&path), Err(E::KeyFile));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(open().current().unwrap().unwrap().api_key == secret);
    let original = home.join("original");
    fs::rename(&path, &original).unwrap();
    assert!(open().status().key_locked && !path.exists());
    app.create_model_key_file(&path).unwrap();
    assert!(open().status().key_locked);
    assert!(load(&data, &original).is_ok());

    // On Unix, opening with a valid master key still leaves legacy data alone.
    let db = connect(&app.db).unwrap();
    db.execute("UPDATE providers SET key=?1", [secret]).unwrap();
    let legacy = open();
    assert!(legacy.status().key_locked && !legacy.status().configured);
    assert!(
        db.query_row("SELECT key=?1 FROM providers", [secret], |r| r
            .get::<_, bool>(0))
            .unwrap()
    );
    assert_eq!(legacy.protect_legacy_model_keys(), Ok(1));
    assert!(open().current().unwrap().unwrap().api_key == secret);
}

#[test]
fn invalid_locations_links_permissions_and_non_regular_files_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let data = home.join("data");
    let keys = home.join("keys");
    fs::create_dir_all(data.join("nested")).unwrap();
    fs::create_dir(&keys).unwrap();
    let path = keys.join("key");
    create(&data, &path).unwrap();
    let inside = data.join("nested/moved");
    fs::rename(&path, &inside).unwrap();
    assert!(load(&data, &inside).is_err());
    fs::rename(&inside, &path).unwrap();
    let mut changed = stat(&path).unwrap();
    changed.st_uid ^= 1;
    assert!(!private_file(&changed));
    for mode in [0o700, 0o644, 0o640, 0o620, 0o602, 0o604, 0o000] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        assert!(load(&data, &path).is_err());
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let hard_link = home.join("also-key");
    fs::hard_link(&path, &hard_link).unwrap();
    assert!(load(&data, &path).is_err() && load(&data, &hard_link).is_err());
    fs::remove_file(hard_link).unwrap();
    assert!(load(&data, &path).is_ok());
    symlink(&path, home.join("link")).unwrap();
    symlink(&keys, home.join("linked")).unwrap();
    rustix::fs::mkfifoat(rustix::fs::CWD, home.join("fifo"), Mode::RUSR | Mode::WUSR).unwrap();
    for invalid in [
        data.join("key"),
        data.join("nested/key"),
        home.join("link"),
        home.join("linked/key"),
        home.join("linked/new"),
        keys.join("../key"),
        keys.clone(),
        home.join("fifo"),
        "relative".into(),
        path.join("."),
    ] {
        assert!(load(&data, &invalid).is_err());
        assert_eq!(create(&data, &invalid), Err(E::KeyFile));
    }
    assert!(!data.join("key").exists() && !keys.join("new").exists());
    for len in [0, 31, 33] {
        fs::write(&path, vec![1; len]).unwrap();
        assert!(load(&data, &path).is_err());
    }
}
