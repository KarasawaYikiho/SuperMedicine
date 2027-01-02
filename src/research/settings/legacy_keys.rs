//! Migrate only exact legacy records. Unknown envelopes, invalid bindings and
//! damaged text stay locked in the database, even when other rows can migrate.
use super::*;
use zeroize::Zeroizing;

pub(super) fn protect(service: &Research) -> Result<usize> {
    let mut conn = connect(&service.db)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut pending = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT name,model,url,format,revision,key FROM providers
             WHERE key<>'' ORDER BY name",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let fields = [
                row.get_ref(0)?,
                row.get_ref(1)?,
                row.get_ref(2)?,
                row.get_ref(3)?,
                row.get_ref(4)?,
                row.get_ref(5)?,
            ];
            let [
                Ok(id),
                Ok(model),
                Ok(url),
                Ok(format),
                Ok(revision),
                Ok(key),
            ] = fields.map(|field| field.as_str())
            else {
                continue;
            };
            // Legacy storage was restricted to nonempty ASCII graphic bytes.
            // Every sealed format reserves a space in its versioned prefix.
            if key.is_empty()
                || !valid_plaintext(key)
                || !Uuid::parse_str(revision)
                    .is_ok_and(|v| !v.is_nil() && v.to_string() == revision)
            {
                continue;
            }
            let edit = ProviderEdit {
                provider: id.into(),
                model: model.into(),
                api_format: format.into(),
                base_url: url.into(),
                ..Default::default()
            };
            let Ok(mut profile) = Profile::new(&edit, key.into(), revision.into()) else {
                continue;
            };
            let original = Zeroizing::new(std::mem::take(&mut profile.api_key));
            if profile.provider != id
                || profile.model != model
                || profile.api_format != format
                || profile.base_url != url
            {
                continue;
            }
            let sealed = Binding {
                provider: id,
                url,
                format,
                revision,
            }
            .seal(&service.store, key)?;
            pending.push((profile, original, sealed));
        }
    }
    let count = pending.len();
    for (profile, original, sealed) in pending {
        if tx.execute(
            "UPDATE providers SET key=?1 WHERE name=?2 AND model=?3 AND url=?4
             AND format=?5 AND revision=?6 AND key=?7",
            params![
                sealed,
                profile.provider,
                profile.model,
                profile.base_url,
                profile.api_format,
                profile.revision,
                original.as_str()
            ],
        )? != 1
        {
            return Err(E::Storage);
        }
    }
    tx.commit()?;
    Ok(count)
}
