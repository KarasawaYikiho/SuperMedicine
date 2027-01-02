//! Report one native task independently of the health of unrelated runs.
//! Facts come from the same read transaction. A failed task may be complete.
use super::{E, Research, Result, SAMPLE, Value, connect, consistent, json, params};
use crate::research::harness::Progress;
use rusqlite::OptionalExtension;
use uuid::Uuid;

#[derive(Default)]
struct Gaps {
    count: u64,
    sample: Vec<Value>,
}
impl Gaps {
    fn add(&mut self, attempt: u32, start: u64, end: u64) {
        self.count += end.saturating_sub(start);
        let remaining = SAMPLE as usize - self.sample.len();
        for seq in start..end.min(start + remaining as u64) {
            self.sample.push(json!({"attempt":attempt,"seq":seq}));
        }
    }
}

// Never copy an unexpected database string into the diagnostic report.
fn stage(state: &str, status: &str) -> Option<&'static str> {
    match (state, status) {
        ("running", "dispatch") => Some("dispatch"),
        ("running", "authorized_local") => Some("authorized_local"),
        ("running", "authorized_remote") => Some("authorized_remote"),
        ("running", "delta") => Some("delta"),
        ("running", "alpha") => Some("alpha"),
        ("running", "beta") => Some("beta"),
        ("completed", "success") => Some("success"),
        ("cancelled", "cancelled") => Some("cancelled"),
        ("cancelled", "expired") => Some("expired"),
        ("failed", code) => [
            E::Config,
            E::ReadOnly,
            E::Unconfigured,
            E::KeyChange,
            E::LockedKey,
            E::Consent,
            E::ModelChanged,
            E::SourceChanged,
            E::Policy,
            E::NoEvidence,
            E::Input,
            E::Sensitive,
            E::Authentication,
            E::RateLimit,
            E::Transport,
            E::Timeout,
            E::Incomplete,
            E::Citation,
            E::Rejected,
            E::Storage,
            E::Busy,
            E::NoCheckpoint,
        ]
        .iter()
        .map(E::code)
        .find(|known| *known == code),
        _ => None,
    }
}

impl Research {
    pub fn checkpoint(&self, workspace_instance: &str, task_id: &str) -> Result<Value> {
        if workspace_instance.trim().is_empty() || workspace_instance.len() > 256 {
            return Err(E::Input);
        }
        let id = Uuid::parse_str(task_id).map_err(|_| E::Input)?.to_string();
        let mut db = connect(&self.db)?;
        let tx = db.transaction()?;
        let (state, status, raw, multi, attempts, seq, updated, elapsed) = tx
            .query_row(
                "SELECT state,status,snapshot,multi,attempts,seq,updated,duration_ms
             FROM research_runs WHERE workspace=?1 AND id=?2",
                params![workspace_instance, id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                        row.get::<_, u32>(4)?,
                        row.get::<_, u32>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, u64>(7)?,
                    ))
                },
            )
            .optional()?
            .ok_or(E::NoCheckpoint)?;
        let structure = consistent(&tx, workspace_instance, Some(&id))?;
        let mut notes = Vec::new();
        if !structure {
            notes.push("event_sequence_mismatch");
        }
        if Progress::read(&raw, multi, state == "completed")
            .and_then(|snapshot| snapshot.verify_trace(&tx, &id))
            .is_err()
        {
            notes.push("snapshot_mismatch");
        }
        let mut preview = Vec::new();
        let mut total = 0u64;
        let mut gaps = Gaps::default();
        let mut observed = 0u32;
        let mut last_attempt = 0u32;
        let mut next = 0u64;
        let mut last_elapsed = 0u64;
        let mut marks_ok = true;
        let mut tail_matches = false;
        {
            let mut query = tx.prepare(
                "SELECT attempt,seq,state,status,recorded,duration_ms
                 FROM research_events WHERE run_id=?1 ORDER BY attempt,seq",
            )?;
            let mut rows = query.query([&id])?;
            while let Some(row) = rows.next()? {
                let attempt: u32 = row.get(0)?;
                let position: u32 = row.get(1)?;
                let kind: String = row.get(2)?;
                let label: String = row.get(3)?;
                let time: i64 = row.get(4)?;
                let duration: u64 = row.get(5)?;
                let code = stage(&kind, &label);
                if last_attempt != attempt {
                    last_attempt = attempt;
                    next = 0;
                    last_elapsed = 0;
                    if attempt <= attempts {
                        observed += 1;
                    }
                }
                gaps.add(attempt, next, u64::from(position));
                next = u64::from(position) + 1;
                marks_ok &= code.is_some()
                    && (position == 0) == (label == "dispatch")
                    && (kind != "completed" || attempt == attempts)
                    && duration >= last_elapsed;
                last_elapsed = duration;
                tail_matches = attempt == attempts
                    && position == seq
                    && kind == state
                    && label == status
                    && time == updated
                    && duration == elapsed;
                if preview.len() < SAMPLE as usize {
                    let safe_state = if code.is_some() {
                        kind.as_str()
                    } else {
                        "invalid"
                    };
                    preview.push(json!({"attempt":attempt,"seq":position,"state":safe_state,
                         "status":code.unwrap_or("invalid"),"recorded":time,"duration_ms":duration}));
                }
                total += 1;
            }
        }
        if last_attempt <= attempts {
            gaps.add(
                attempts,
                if last_attempt == attempts { next } else { 0 },
                u64::from(seq) + 1,
            );
        }
        if !marks_ok {
            notes.push("invalid_event");
        }
        if !tail_matches {
            notes.push("current_event_mismatch");
        }
        let complete = notes.is_empty() && observed == attempts && gaps.count == 0;
        tx.commit()?;
        Ok(json!({
            "task_id":id,"origin":"native","attempts":attempts,
            "missing_attempt_count":attempts.saturating_sub(observed),
            "total_steps":total,"steps":preview,"steps_truncated":total>SAMPLE as u64,
            "missing_step_count":gaps.count,"missing_steps":gaps.sample,
            "missing_steps_truncated":gaps.count>SAMPLE as u64,
            "structurally_complete":complete,"complete":complete,
            "final_state_success":complete && state=="completed" && status=="success",
            "warnings":notes,"sample_limit":SAMPLE
        }))
    }
}
