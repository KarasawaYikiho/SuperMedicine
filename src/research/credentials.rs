//! Startup never stores process credentials. Explicit imports require protected
//! storage. A validated plaintext key cannot contain the sealed format's spaces.
use super::{ResearchError as E, Result};
#[cfg(any(unix, test))]
use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};
#[cfg(any(windows, unix, test))]
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(any(unix, test))]
use std::sync::Arc;
#[cfg(windows)]
use windows_dpapi::{Scope, decrypt_data, encrypt_data};
#[cfg(any(unix, test))]
use zeroize::Zeroizing;

#[cfg(unix)]
mod key_file;
#[cfg(unix)]
pub(super) use key_file::create;
#[cfg(test)]
mod tests;

#[cfg(windows)]
const PREFIX: &str = "DPAPI user v1 ";
#[cfg(any(unix, test))]
const FILE_PREFIX: &str = "SM key file v1 ";

/// Take one snapshot at startup. No profile or web request can select a file.
#[derive(Clone)]
pub(super) enum Store {
    #[cfg(windows)]
    Windows,
    #[cfg(any(unix, test))]
    File(Arc<RandomizedNonceKey>),
    #[cfg(any(not(windows), test))]
    Unavailable,
}

impl Store {
    pub fn configured(_root: &std::path::Path) -> Self {
        #[cfg(unix)]
        {
            #[cfg(not(test))]
            let location = std::env::var_os("SM_MODEL_KEY_FILE").map(std::path::PathBuf::from);
            #[cfg(test)]
            let location: Option<std::path::PathBuf> = None;
            location
                .and_then(|path| key_file::load(_root, &path).ok())
                .unwrap_or(Self::Unavailable)
        }
        #[cfg(not(unix))]
        Self::isolated()
    }

    pub fn isolated() -> Self {
        #[cfg(windows)]
        {
            Self::Windows
        }
        #[cfg(all(unix, test))]
        {
            // Existing tests reopen their synthetic databases, without ever
            // consulting an operator's environment or touching their key file.
            static FIXTURE: std::sync::OnceLock<Store> = std::sync::OnceLock::new();
            FIXTURE
                .get_or_init(|| Self::file(&random_key().unwrap()).unwrap())
                .clone()
        }
        #[cfg(not(any(windows, all(unix, test))))]
        {
            Self::Unavailable
        }
    }

    #[cfg(any(unix, test))]
    pub(super) fn file(bytes: &[u8; 32]) -> Result<Self> {
        RandomizedNonceKey::new(&AES_256_GCM, bytes)
            .map(|key| Self::File(Arc::new(key)))
            .map_err(|_| E::KeyFile)
    }

    pub fn kind(&self) -> &'static str {
        match self {
            #[cfg(windows)]
            Self::Windows => "windows_dpapi_user",
            #[cfg(any(unix, test))]
            Self::File(_) => "model_key_file",
            #[cfg(any(not(windows), test))]
            Self::Unavailable => "unavailable",
        }
    }

    pub fn available(&self) -> bool {
        match self {
            #[cfg(windows)]
            Self::Windows => true,
            #[cfg(any(unix, test))]
            Self::File(_) => true,
            #[cfg(any(not(windows), test))]
            Self::Unavailable => false,
        }
    }
}

#[cfg(any(unix, test))]
fn random_key() -> Result<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    aws_lc_rs::rand::fill(&mut key[..]).map_err(|_| E::KeyFile)?;
    Ok(key)
}

pub(super) fn valid_plaintext(key: &str) -> bool {
    key.len() <= 4096 && key.bytes().all(|b| b.is_ascii_graphic())
}

pub(super) struct Binding<'a> {
    pub provider: &'a str,
    pub url: &'a str,
    pub format: &'a str,
    pub revision: &'a str,
}

impl Binding<'_> {
    #[cfg(any(windows, unix, test))]
    fn context(&self, domain: &str) -> Result<Vec<u8>> {
        serde_json::to_vec(&(domain, self.provider, self.url, self.format, self.revision))
            .map_err(|_| E::Storage)
    }

    pub fn seal(&self, store: &Store, key: &str) -> Result<String> {
        if key.is_empty() {
            return Ok(String::new());
        }
        if !valid_plaintext(key) {
            return Err(E::Storage);
        }
        match store {
            #[cfg(windows)]
            Store::Windows => {
                let context = self.context("supermedicine.native.key.v1")?;
                let encrypted = encrypt_data(key.as_bytes(), Scope::User, Some(&context))
                    .map_err(|_| E::LockedKey)?;
                Ok(format!("{PREFIX}{}", STANDARD.encode(encrypted)))
            }
            #[cfg(any(unix, test))]
            Store::File(cipher) => {
                let mut body = Zeroizing::new(key.as_bytes().to_vec());
                let nonce = cipher
                    .seal_in_place_append_tag(Aad::from(self.context(FILE_PREFIX)?), &mut *body)
                    .map_err(|_| E::KeyFile)?;
                let sealed = [nonce.as_ref().as_slice(), body.as_slice()].concat();
                Ok(format!("{FILE_PREFIX}{}", STANDARD.encode(sealed)))
            }
            #[cfg(any(not(windows), test))]
            Store::Unavailable => Err(E::KeyFile),
        }
    }

    /// None is a locked key, distinct from an explicitly keyless local profile.
    pub fn read(&self, store: &Store, stored: &str) -> Option<String> {
        if stored.is_empty() {
            return Some(String::new());
        }
        match store {
            #[cfg(windows)]
            Store::Windows => {
                let encoded = stored.strip_prefix(PREFIX)?;
                if encoded.is_empty() || encoded.len() > 65536 {
                    return None;
                }
                let encrypted = STANDARD.decode(encoded).ok()?;
                let context = self.context("supermedicine.native.key.v1").ok()?;
                let plain = decrypt_data(&encrypted, Scope::User, Some(&context)).ok()?;
                let key = String::from_utf8(plain).ok()?;
                (!key.is_empty() && valid_plaintext(&key)).then_some(key)
            }
            #[cfg(any(unix, test))]
            Store::File(cipher) => {
                let encoded = stored.strip_prefix(FILE_PREFIX)?;
                if encoded.len() > 8192 {
                    return None;
                }
                let mut sealed = Zeroizing::new(STANDARD.decode(encoded).ok()?);
                let (nonce, body) = sealed.split_at_mut_checked(NONCE_LEN)?;
                let key = cipher
                    .open_in_place(
                        Nonce::try_assume_unique_for_key(nonce).ok()?,
                        Aad::from(self.context(FILE_PREFIX).ok()?),
                        body,
                    )
                    .ok()?;
                let key = std::str::from_utf8(key).ok()?;
                (!key.is_empty() && valid_plaintext(key)).then(|| key.to_owned())
            }
            #[cfg(any(not(windows), test))]
            Store::Unavailable => None,
        }
    }
}

#[cfg(windows)]
pub(super) fn upgrade(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    use rusqlite::params;
    // Run under the same immediate transaction as schema validation. Collect
    // before updating, so changing a row cannot disturb the selection cursor.
    let mut statement = tx.prepare(
        "SELECT name,url,format,revision,key FROM providers
         WHERE key<>'' AND substr(key,1,length(?1))<>?1",
    )?;
    let rows = statement
        .query_map([PREFIX], |r| {
            // A damaged binding must never be replaced with a lossy conversion
            // or used to seal a key. Propagate SQL failures, but isolate rows
            // containing invalid text, including bytes inside STRICT TEXT.
            let fields = [
                r.get_ref(0)?,
                r.get_ref(1)?,
                r.get_ref(2)?,
                r.get_ref(3)?,
                r.get_ref(4)?,
            ];
            let [Ok(provider), Ok(url), Ok(format), Ok(revision), Ok(key)] =
                fields.map(|field| field.as_str())
            else {
                return Ok(None);
            };
            if !valid_plaintext(key) {
                return Ok(None);
            }
            Ok(Some((
                provider.to_owned(),
                url.to_owned(),
                format.to_owned(),
                revision.to_owned(),
                key.to_owned(),
            )))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (provider, url, format, revision, key) in rows.into_iter().flatten() {
        let binding = Binding {
            provider: &provider,
            url: &url,
            format: &format,
            revision: &revision,
        };
        let sealed = binding.seal(&Store::Windows, &key)?;
        if tx.execute(
            "UPDATE providers SET key=?1 WHERE name=?2 AND revision=?3",
            params![sealed, provider, revision],
        )? != 1
        {
            return Err(E::Storage);
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn unrecognized_legacy_keys_stay_locked_without_blocking_the_workspace() {
    use crate::{app::App, research::ProviderEdit};
    let dir = tempfile::tempdir().unwrap();
    let open = || App::isolated(dir.path()).unwrap();
    let app = open();
    let ws = app.library.create_workspace("one", None).unwrap();
    let edit = || ProviderEdit {
        provider: "local".into(),
        model: "demo".into(),
        api_format: "openai".into(),
        base_url: "http://127.0.0.1:11434/v1".into(),
        ..Default::default()
    };
    app.research.save_provider(edit()).unwrap();
    drop(app);
    let db = rusqlite::Connection::open(dir.path().join("research.sqlite3")).unwrap();
    for value in [
        "invalid old value",
        "DPAPI user v2 placeholder",
        "不可用",
        &"a".repeat(4097),
    ] {
        db.execute("UPDATE providers SET key=?1 WHERE name='local'", [value])
            .unwrap();
        let app = open();
        assert_eq!(
            app.library.workspace("one").unwrap().instance_id,
            ws.instance_id
        );
        let status = app.research.status();
        assert!(status.key_locked && !status.configured);
        assert!(app.research.providers().unwrap()[0].key_locked);
        assert!(matches!(
            app.research.save_provider(edit()),
            Err(E::LockedKey)
        ));
        let stored: String = db
            .query_row("SELECT key FROM providers WHERE name='local'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(stored == value);
    }
    let mut clear = edit();
    clear.clear_api_key = true;
    open().research.save_provider(clear).unwrap();
    let status = open().research.status();
    assert!(!status.key_locked && status.configured);

    // SQLite can hold damaged bytes even in a STRICT text column. Opening
    // the library must not rewrite such a value or approve a model call.
    db.execute("UPDATE providers SET key=CAST(X'FF' AS TEXT)", [])
        .unwrap();
    let app = open();
    assert!(app.library.workspace("one").is_ok() && !app.research.status().configured);
    let original: Vec<u8> = db
        .query_row("SELECT CAST(key AS BLOB) FROM providers", [], |r| r.get(0))
        .unwrap();
    assert_eq!(original, [0xff]);
}

#[cfg(all(windows, test))]
#[test]
fn migration_leaves_damaged_binding_bytes_intact_and_seals_the_other_rows() {
    use crate::app::App;
    for field in ["name", "url", "format", "revision"] {
        let dir = tempfile::tempdir().unwrap();
        let open = || App::isolated(dir.path()).unwrap();
        let workspace = open().library.create_workspace("one", None).unwrap();
        let db = rusqlite::Connection::open(dir.path().join("research.sqlite3")).unwrap();
        for name in ["broken", "healthy"] {
            db.execute(
                "INSERT INTO providers (name,model,format,url,key,revision)
                 VALUES (?1,'demo','openai','http://127.0.0.1:11434/v1','synthetic-legacy',?2)",
                rusqlite::params![name, uuid::Uuid::new_v4().to_string()],
            )
            .unwrap();
        }
        db.execute(
            &format!("UPDATE providers SET {field}=CAST(X'FF' AS TEXT) WHERE name='broken'"),
            [],
        )
        .unwrap();
        let bytes = || {
            db.query_row(
                "SELECT CAST(name AS BLOB),CAST(url AS BLOB),CAST(format AS BLOB),
                        CAST(revision AS BLOB),CAST(key AS BLOB)
                 FROM providers WHERE rowid=1",
                [],
                |r| {
                    Ok([
                        r.get::<_, Vec<u8>>(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                    ])
                },
            )
            .unwrap()
        };
        let original = bytes();
        assert!(original.iter().any(|field| field == &[0xff]));
        for _ in 0..2 {
            let app = open();
            assert_eq!(
                app.library.workspace("one").unwrap().instance_id,
                workspace.instance_id
            );
            assert!(bytes() == original);
            let healthy: String = db
                .query_row("SELECT key FROM providers WHERE name='healthy'", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert!(healthy.starts_with(PREFIX) && !healthy.contains("synthetic-legacy"));
        }
    }
}
