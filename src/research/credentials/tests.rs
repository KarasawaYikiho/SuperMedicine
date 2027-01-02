use super::*;
use crate::research::{ProviderEdit, Research, harness::connect};
use rusqlite::params;

fn edit(key: Option<&str>) -> ProviderEdit {
    ProviderEdit {
        provider: "local".into(),
        model: "demo".into(),
        api_format: "openai".into(),
        base_url: "http://127.0.0.1:9920/v1".into(),
        api_key: key.map(str::to_owned),
        ..Default::default()
    }
}

#[test]
fn sealed_credentials_are_randomized_and_bound_to_each_authorized_field() {
    let key = random_key().unwrap();
    let store = Store::file(&key).unwrap();
    let binding = Binding {
        provider: "demo",
        url: "https://example.invalid/v1",
        format: "openai",
        revision: "one",
    };
    let first = binding.seal(&store, "synthetic-key").unwrap();
    assert!(first.starts_with(FILE_PREFIX) && !valid_plaintext(&first));
    assert_ne!(first, binding.seal(&store, "synthetic-key").unwrap());
    assert_eq!(
        binding.read(&store, &first).as_deref(),
        Some("synthetic-key")
    );
    assert!(
        binding
            .read(&Store::file(&random_key().unwrap()).unwrap(), &first)
            .is_none()
    );
    for changed in [
        Binding {
            provider: "other",
            ..binding
        },
        Binding {
            url: "https://other.invalid/v1",
            ..binding
        },
        Binding {
            format: "responses",
            ..binding
        },
        Binding {
            revision: "two",
            ..binding
        },
    ] {
        assert!(changed.read(&store, &first).is_none());
    }
    let mut blob = STANDARD
        .decode(first.strip_prefix(FILE_PREFIX).unwrap())
        .unwrap();
    for index in [0, NONCE_LEN, blob.len() - 1] {
        blob[index] ^= 1;
        let tampered = format!("{FILE_PREFIX}{}", STANDARD.encode(&blob));
        assert!(binding.read(&store, &tampered).is_none());
        blob[index] ^= 1;
    }
    for bad in [
        "legacy",
        "DPAPI user v1 Zm9v",
        "SM key file v1 Zm9v",
        "SM key file v2 Zm9v",
        &format!("{FILE_PREFIX}{}", "Z".repeat(8193)),
    ] {
        assert!(binding.read(&store, bad).is_none());
    }
    let max = "a".repeat(4096);
    assert!(
        binding
            .read(&store, &binding.seal(&store, &max).unwrap())
            .unwrap()
            == max
    );
    assert_eq!(binding.seal(&store, "bad key"), Err(E::Storage));
    assert_eq!(binding.seal(&store, &"k".repeat(4097)), Err(E::Storage));
}

#[test]
fn missing_or_wrong_key_locks_saved_profiles_and_preserves_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let open = |store| Research::open_with(dir.path(), Default::default(), |_| store).unwrap();
    let locked = open(Store::Unavailable);
    assert_eq!(locked.credential_storage(), "unavailable");
    let secret = "synthetic-key-value";
    assert!(matches!(
        locked.save_provider(edit(Some(secret))),
        Err(E::KeyFile)
    ));
    assert!(locked.providers().unwrap().is_empty());
    locked.save_provider(edit(None)).unwrap();
    assert!(locked.status().configured);
    let key = random_key().unwrap();
    let app = open(Store::file(&key).unwrap());
    assert_eq!(app.credential_storage(), "model_key_file");
    app.save_provider(edit(Some(secret))).unwrap();
    let stored = || {
        connect(&app.db)
            .unwrap()
            .query_row("SELECT key FROM providers", [], |r| r.get::<_, String>(0))
            .unwrap()
    };
    let first = stored();
    assert!(first.starts_with(FILE_PREFIX) && !first.contains(secret));
    for invalid in [&locked, &open(Store::file(&random_key().unwrap()).unwrap())] {
        let p = invalid.current().unwrap().unwrap();
        assert!(p.key_locked && !p.ready() && p.api_key.is_empty());
        assert!(matches!(
            invalid.save_provider(edit(None)),
            Err(E::LockedKey)
        ));
        assert_eq!(stored(), first);
    }
    let reopened = open(Store::file(&key).unwrap());
    assert!(reopened.current().unwrap().unwrap().api_key == secret);
    let mut other = edit(None);
    other.base_url = "https://example.invalid/v1".into();
    assert!(matches!(reopened.save_provider(other), Err(E::KeyChange)));
    reopened.save_provider(edit(None)).unwrap();
    assert_ne!(stored(), first);
    assert!(app.current().unwrap().unwrap().api_key == secret);
    assert!(
        !std::fs::read(&app.db)
            .unwrap()
            .windows(secret.len())
            .any(|v| v == secret.as_bytes())
    );
    let mut clear = edit(None);
    clear.clear_api_key = true;
    locked.save_provider(clear).unwrap();
    assert!(locked.status().configured && stored().is_empty());
}

#[test]
fn explicit_migration_skips_unrecognized_records_and_rolls_back_partial_work() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = Research::isolated(dir.path()).unwrap();
    app.store = Store::Unavailable;
    app.save_provider(edit(None)).unwrap();
    let db = connect(&app.db).unwrap();
    let secret = "synthetic-legacy-key";
    db.execute("UPDATE providers SET key=?1", [secret]).unwrap();
    for (id, value) in [
        ("another", secret),
        ("empty", ""),
        ("future", "SM key file v3 Zm9v"),
        ("windows", "DPAPI user v1 Zm9v"),
        ("damaged", "invalid key"),
        ("malformed", secret),
        ("bad-rev", secret),
        ("bad-url", secret),
    ] {
        db.execute(
            "INSERT INTO providers(name,model,url,format,key,revision)
                    SELECT ?1,model,url,format,?2,?3 FROM providers WHERE name='local'",
            params![id, value, uuid::Uuid::new_v4().to_string()],
        )
        .unwrap();
    }
    db.execute_batch(
        "UPDATE providers SET key=CAST(X'FF' AS TEXT) WHERE name='malformed';
                      UPDATE providers SET revision='invalid' WHERE name='bad-rev';
                      UPDATE providers SET url='http://localhost:9920/v1' WHERE name='bad-url';",
    )
    .unwrap();
    let snapshot = || {
        db.prepare("SELECT name, CAST(key AS BLOB) FROM providers ORDER BY name")
            .unwrap()
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<std::collections::BTreeMap<_, _>>>()
            .unwrap()
    };
    let before = snapshot();
    assert!(app.status().key_locked && !app.status().configured);
    assert_eq!(
        app.check_archive_credential([secret].into_iter()),
        Err(E::Sensitive)
    );
    assert_eq!(app.protect_legacy_model_keys(), Err(E::KeyFile));
    app.store = Store::file(&random_key().unwrap()).unwrap();
    assert!(app.status().key_locked && !app.status().configured);
    assert!(snapshot() == before);
    db.execute_batch(
        "CREATE TRIGGER deny_update BEFORE UPDATE ON providers WHEN NEW.name='local'
                      BEGIN SELECT RAISE(ABORT,'denied'); END;",
    )
    .unwrap();
    assert_eq!(app.protect_legacy_model_keys(), Err(E::Storage));
    assert!(snapshot() == before);
    db.execute_batch("DROP TRIGGER deny_update").unwrap();
    assert_eq!(app.protect_legacy_model_keys(), Ok(2));
    let after = snapshot();
    for (name, key) in before {
        if matches!(name.as_str(), "local" | "another") {
            assert!(after[&name].starts_with(FILE_PREFIX.as_bytes()));
        } else {
            assert!(after[&name] == key);
        }
    }
    assert!(app.current().unwrap().unwrap().api_key == secret);
    assert_eq!(app.protect_legacy_model_keys(), Ok(0));
    assert!(snapshot() == after);
}
