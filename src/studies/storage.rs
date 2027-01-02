use super::*;

pub(super) fn init(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(include_str!("schema.sql"))?;
    Ok(())
}
fn initialized(tx: &Transaction<'_>) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='study_revisions')",
        [],
        |r| r.get(0),
    )?)
}
fn version(r: &rusqlite::Row<'_>) -> rusqlite::Result<Version> {
    Ok(Version {
        version: r.get(3)?,
        config: Config {
            id: r.get(0)?,
            title: r.get(1)?,
            template: r.get(2)?,
        },
    })
}
pub(super) fn config(tx: &Transaction<'_>, ws: &str, key: &str) -> Result<Version> {
    if !valid_key(key) {
        return Err(Error::InvalidRecord);
    }
    if let Some(title) = catalog().template_name(key) {
        return Ok(Version {
            version: 0,
            config: Config {
                id: key.into(),
                title: title.into(),
                template: key.into(),
            },
        });
    }
    if !initialized(tx)? {
        return Err(Error::RecordNotFound);
    }
    tx.query_row(
        "SELECT id,title,template,version FROM study_configs WHERE workspace=?1 AND id=?2",
        params![ws, key],
        version,
    )
    .optional()?
    .ok_or(Error::RecordNotFound)
}
pub(super) fn read(
    tx: &Transaction<'_>,
    ws: &str,
    key: &str,
    revision: Option<i64>,
) -> Result<Session> {
    if !valid_key(key) || revision.is_some_and(|n| n <= 0) {
        return Err(Error::InvalidRecord);
    }
    if !initialized(tx)? {
        return Err(Error::RecordNotFound);
    }
    let (revision, action, updated_at, body): (i64, String, String, String) = tx
        .query_row(
            "SELECT revision,action,updated_at,snapshot FROM study_revisions
         WHERE workspace=?1 AND session=?2 AND (?3 IS NULL OR revision=?3)
         ORDER BY revision DESC LIMIT 1",
            params![ws, key, revision],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(Error::RecordNotFound)?;
    let snapshot: Snapshot = serde_json::from_str(&body).map_err(|_| Error::Integrity)?;
    records::validate(&snapshot.data).map_err(|_| Error::Integrity)?;
    if snapshot.data.template != snapshot.config.config.template
        || snapshot.archive_id.is_some() != (snapshot.phase == Phase::Archived)
    {
        return Err(Error::Integrity);
    }
    Ok(Session {
        session_file: key.into(),
        revision,
        action,
        updated_at,
        snapshot,
    })
}
pub(super) fn append(
    tx: &Transaction<'_>,
    ws: &str,
    id: &str,
    revision: i64,
    action: &str,
    s: &Snapshot,
) -> Result<Session> {
    records::validate(&s.data)?;
    let body = serde_json::to_string(s).map_err(|_| Error::InvalidRecord)?;
    if tx.execute(
        "INSERT INTO study_revisions(workspace,session,revision,action,snapshot)
         VALUES(?1,?2,?3,?4,?5) ON CONFLICT(workspace,session,revision) DO NOTHING",
        params![ws, id, revision, action, body],
    )? != 1
    {
        return Err(Error::StaleRecord);
    }
    read(tx, ws, id, Some(revision))
}
pub(super) fn list(tx: &Transaction<'_>, ws: &str, offset: u32) -> Result<Page> {
    if !initialized(tx)? {
        return Ok(Page::default());
    }
    let mut configs = tx
        .prepare(
            "SELECT id,title,template,version FROM study_configs
         WHERE workspace=?1 ORDER BY id LIMIT 41 OFFSET ?2",
        )?
        .query_map(params![ws, offset], version)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stmt = tx.prepare(
        "SELECT s.session,s.revision,s.updated_at,
                json_extract(s.snapshot,'$.data.title'),json_extract(s.snapshot,'$.phase')
         FROM study_revisions s WHERE s.workspace=?1 AND s.revision=(
             SELECT MAX(r.revision) FROM study_revisions r
             WHERE r.workspace=s.workspace AND r.session=s.session)
         ORDER BY s.updated_at DESC,s.session LIMIT 41 OFFSET ?2",
    )?;
    let mut sessions = stmt
        .query_map(params![ws, offset], |r| {
            let phase = match r.get::<_, String>(4)?.as_str() {
                "draft" => Phase::Draft,
                "review" => Phase::Review,
                "archived" => Phase::Archived,
                _ => return Err(rusqlite::Error::InvalidQuery),
            };
            Ok(Summary {
                session_file: r.get(0)?,
                revision: r.get(1)?,
                updated_at: r.get(2)?,
                title: r.get(3)?,
                phase,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let more = sessions.len() > 40 || configs.len() > 40;
    configs.truncate(40);
    sessions.truncate(40);
    Ok(Page {
        sessions,
        configs,
        more,
    })
}
