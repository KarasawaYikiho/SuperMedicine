//! Project-scoped diagnostics over immutable per-attempt events. Only bounded
//! samples leave this module. Counts and rates include every recorded attempt.
mod checkpoint;
mod offline;
#[cfg(test)]
mod tests;

use rusqlite::{Connection, params};
use serde_json::{Value, json};

use super::{Research, ResearchError as E, Result, harness::connect};

const SAMPLE: i64 = 100;

pub(super) fn verify(db: &Connection, workspace: &str) -> Result<()> {
    if !consistent(db, workspace, None)? {
        return Err(E::Storage);
    }
    Ok(())
}

fn consistent(db: &Connection, workspace: &str, task: Option<&str>) -> Result<bool> {
    let damaged: bool = db.query_row(
        "WITH attempts AS (
             SELECT r.id,r.attempts,r.state AS current_state,e.attempt,min(e.seq) AS first_seq,
                 max(e.seq) AS last_seq,count(*) AS steps,
                 sum(e.state!='running') AS endings,
                 max(CASE WHEN e.state!='running' THEN e.seq END) AS terminal_seq,
                 sum(e.seq=0 AND e.status='dispatch') AS starts
             FROM research_runs r JOIN research_events e ON r.id=e.run_id
             WHERE r.workspace=?1 AND (?2 IS NULL OR r.id=?2) GROUP BY r.id,e.attempt
         ) SELECT EXISTS(
             SELECT 1 FROM attempts WHERE attempt>attempts OR first_seq!=0 OR last_seq+1!=steps OR starts!=1
                 OR endings!=(attempt<attempts OR current_state!='running')
                 OR (endings=1 AND terminal_seq!=last_seq)
             UNION ALL
             SELECT 1 FROM research_runs r WHERE r.workspace=?1 AND (?2 IS NULL OR r.id=?2) AND
                 (r.attempts!=(SELECT count(*) FROM attempts a WHERE a.id=r.id)
                  OR NOT EXISTS(SELECT 1 FROM research_events e WHERE e.run_id=r.id
                     AND e.attempt=r.attempts AND e.seq=r.seq AND e.status=r.status AND e.state=r.state))
         )",
            params![workspace,task],|r|r.get(0))?;
    Ok(!damaged)
}

fn performance(db: &Connection, workspace: &str) -> Result<Value> {
    let mut stmt = db.prepare(
        "SELECT r.multi,count(*),sum(e.state='completed'),sum(e.state='failed'),
           sum(e.state='cancelled'),avg(e.duration_ms),max(e.duration_ms),sum(e.attempt>1)
         FROM research_events e JOIN research_runs r ON r.id=e.run_id
         WHERE r.workspace=?1 AND e.state!='running' GROUP BY r.multi ORDER BY r.multi",
    )?;
    let mut rows = stmt.query([workspace])?;
    let mut report = json!({});
    while let Some(row) = rows.next()? {
        let key = if row.get::<_, bool>(0)? {
            "multi"
        } else {
            "single"
        };
        let total: i64 = row.get(1)?;
        let successes: i64 = row.get(2)?;
        report[key] = json!({
            "total":total, "success":successes, "failed":row.get::<_,i64>(3)?,
            "cancelled":row.get::<_,i64>(4)?, "success_rate":successes as f64/total as f64,
            "avg_duration_ms":row.get::<_,f64>(5)?, "max_duration_ms":row.get::<_,i64>(6)?,
            "retry_attempts":row.get::<_,i64>(7)?
        });
    }
    Ok(report)
}

fn audit(db: &Connection, workspace: &str) -> Result<Value> {
    let mut stmt = db.prepare(
        "SELECT e.status,count(*),max(e.recorded) FROM research_events e
         JOIN research_runs r ON r.id=e.run_id WHERE r.workspace=?1 AND e.status IN (
            'authorized_local','authorized_remote','permission_denied',
            'remote_confirmation_required','model_changed','evidence_changed','sensitive_input')
         GROUP BY e.status ORDER BY e.status",
    )?;
    let mut rows = stmt.query([workspace])?;
    let mut entries = Vec::new();
    let mut denied = 0i64;
    let mut allowed = 0i64;
    while let Some(row) = rows.next()? {
        let status: String = row.get(0)?;
        let count: i64 = row.get(1)?;
        let decision = if status.starts_with("authorized_") {
            allowed += count;
            "allowed"
        } else {
            denied += count;
            "denied"
        };
        entries.push(
            json!({"code":status,"result":decision,"count":count,"last_at":row.get::<_,i64>(2)?}),
        );
    }
    Ok(json!({"scope":"model_requests","allowed":allowed,"denied":denied,"entries":entries}))
}

fn patterns(db: &Connection, workspace: &str) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(
        "WITH terminal AS (
           SELECT e.state,e.recorded,e.rowid AS idx,
             sum(e.state!='failed') OVER (ORDER BY e.recorded,e.rowid) AS grp
           FROM research_events e JOIN research_runs r ON r.id=e.run_id
           WHERE r.workspace=?1 AND e.state!='running'
         ) SELECT min(recorded), max(recorded), count(*) FROM terminal
           WHERE state='failed' GROUP BY grp HAVING count(*)>=3
           ORDER BY max(recorded) DESC,max(idx) DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![workspace, SAMPLE], |r| {
        Ok(json!({"start":r.get::<_,i64>(0)?,"end":r.get::<_,i64>(1)?,
                  "consecutive_failures":r.get::<_,i64>(2)?}))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn anomalies(db: &Connection, workspace: &str) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(
        "SELECT (e.recorded/60)*60 AS minute,count(*) FROM research_events e
         JOIN research_runs r ON r.id=e.run_id WHERE r.workspace=?1 AND e.seq=0
         GROUP BY minute HAVING count(*)>100 ORDER BY minute DESC LIMIT ?2",
    )?;
    let rows=stmt.query_map(params![workspace,SAMPLE],|r| {
        Ok(json!({"type":"high_frequency","minute":r.get::<_,i64>(0)?,"attempts":r.get::<_,i64>(1)?}))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

impl Research {
    pub fn monitor(&self, workspace_instance: &str) -> Result<Value> {
        if workspace_instance.trim().is_empty() || workspace_instance.len() > 256 {
            return Err(E::Input);
        }
        let mut db = connect(&self.db)?;
        let tx = db.transaction()?;
        verify(&tx, workspace_instance)?;
        let (runs, attempts, active): (i64, i64, i64) = tx.query_row(
            "SELECT count(*),coalesce(sum(attempts),0),coalesce(sum(state='running'),0)
             FROM research_runs WHERE workspace=?1",
            [workspace_instance],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let audit = audit(&tx, workspace_instance)?;
        let summary = json!({
            "checkpoints":{"structurally_complete":true,"runs":runs,"attempts":attempts,"running":active},
            "role_checkpoints":super::harness::role_checkpoints(&tx,workspace_instance)?,
            "performance":performance(&tx,workspace_instance)?,
            "denied_actions":audit["denied"],"permission_audit":audit,
            "failure_patterns":patterns(&tx,workspace_instance)?,
            "anomalies":anomalies(&tx,workspace_instance)?,
            "sample_limit":SAMPLE
        });
        tx.commit()?;
        Ok(summary)
    }
}
