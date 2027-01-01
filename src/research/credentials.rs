//! Credentials in the native database only. External config and environment
//! values are never copied into the store. A space cannot occur in a validated
//! plaintext key, so an earlier client cannot mistake a sealed blob for a key.
use super::{ResearchError as E, Result};
#[cfg(windows)]
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(windows)]
use windows_dpapi::{Scope, decrypt_data, encrypt_data};

const PREFIX: &str = "DPAPI user v1 ";

pub(super) struct Binding<'a> {
    pub provider: &'a str,
    pub url: &'a str,
    pub format: &'a str,
    pub revision: &'a str,
}

impl Binding<'_> {
    #[cfg(windows)]
    fn context(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(&(
            "supermedicine.native.key.v1",
            self.provider,
            self.url,
            self.format,
            self.revision,
        ))
        .map_err(|_| E::Storage)
    }

    pub fn seal(&self, key: &str) -> Result<String> {
        if key.is_empty() {
            return Ok(String::new());
        }
        if key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(E::Storage);
        }
        #[cfg(windows)]
        {
            let encrypted = encrypt_data(key.as_bytes(), Scope::User, Some(&self.context()?))
                .map_err(|_| E::LockedKey)?;
            Ok(format!("{PREFIX}{}", STANDARD.encode(encrypted)))
        }
        #[cfg(not(windows))]
        {
            Ok(key.to_owned())
        }
    }

    /// None is a locked key, distinct from an explicitly keyless local profile.
    pub fn read(&self, stored: &str) -> Option<String> {
        if stored.is_empty() {
            return Some(String::new());
        }
        #[cfg(windows)]
        {
            let encoded = stored.strip_prefix(PREFIX)?;
            if encoded.is_empty() || encoded.len() > 65536 {
                return None;
            }
            let encrypted = STANDARD.decode(encoded).ok()?;
            let plain = decrypt_data(&encrypted, Scope::User, Some(&self.context().ok()?)).ok()?;
            let key = String::from_utf8(plain).ok()?;
            (!key.is_empty()).then_some(key)
        }
        #[cfg(not(windows))]
        {
            // A Windows backup must never send encoded ciphertext as a bearer token.
            let _ = (self.provider, self.url, self.format, self.revision);
            (!stored.starts_with(PREFIX)).then(|| stored.to_owned())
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
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (provider, url, format, revision, key) in rows {
        let binding = Binding {
            provider: &provider,
            url: &url,
            format: &format,
            revision: &revision,
        };
        let sealed = binding.seal(&key)?;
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
