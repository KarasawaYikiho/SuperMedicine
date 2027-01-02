//! A role is a verified event in a particular attempt, not a mutable global
//! copy of a provider's output. Retrying another stage must not change its ID
//! or timestamp. Return only the bounded audit metadata for this workspace.
use super::{Connection, E, Progress, Result, Uuid};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(in crate::research) fn checkpoints(db: &Connection, workspace: &str) -> Result<Value> {
    let mut stmt = db.prepare(
        "WITH stages AS (
           SELECT e.run_id,e.attempt,e.seq,e.recorded,e.rowid AS ordinal,
                  CASE WHEN e.state='completed' THEN 'gamma' ELSE e.status END AS role
           FROM research_events e JOIN research_runs r ON r.id=e.run_id
           WHERE r.workspace=?1 AND r.multi=1 AND (
              (e.state='running' AND e.status IN ('delta','alpha','beta'))
              OR (e.state='completed' AND e.status='success'))
         ), ranked AS (
           SELECT *,row_number() OVER (PARTITION BY role ORDER BY recorded DESC,ordinal DESC) AS n
           FROM stages
         )
         SELECT ranked.role,r.id,r.state,r.snapshot,ranked.attempt,ranked.seq,ranked.recorded
         FROM ranked JOIN research_runs r ON r.id=ranked.run_id WHERE ranked.n=1",
    )?;
    let mut rows = stmt.query([workspace])?;
    let mut checked = BTreeSet::new();
    let mut out = json!({});
    while let Some(row) = rows.next()? {
        let role: String = row.get(0)?;
        let id: String = row.get(1)?;
        let state: String = row.get(2)?;
        if checked.insert(id.clone()) {
            Uuid::parse_str(&id).map_err(|_| E::Storage)?;
            let snapshot = Progress::read(&row.get::<_, String>(3)?, true, state == "completed")?;
            snapshot.verify_trace(db, &id)?;
        }
        out[role] = json!({"run_id":id,"run_state":state,"attempt":row.get::<_,u32>(4)?,
            "seq":row.get::<_,u32>(5)?,"recorded":row.get::<_,i64>(6)?});
    }
    Ok(out)
}
