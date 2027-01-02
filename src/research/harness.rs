//! The database is opened only for short local transactions. A request never
//! holds a write lock across network I/O. Attempts fence cancelled/expired
//! workers so a stale result cannot overwrite a newer recovery.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod roles;
pub(super) use roles::checkpoints as role_checkpoints;

use super::{
    AskOptions, Evidence, Excerpt, Profile, Research, ResearchError as E, Result, Usage, guard,
};

const APP_ID: i64 = 0x534d5253; // SMRS
const SCHEMA: &str = include_str!("schema.sql");

pub(super) fn digest<T: Serialize>(value: &T) -> Result<String> {
    let bytes = serde_json::to_vec(value).map_err(|_| E::Input)?;
    Ok(crate::checksum::sha256(&bytes))
}

fn secure_files(path: &Path) -> Result<()> {
    let dir = path.parent().ok_or(E::Storage)?;
    let meta = fs::symlink_metadata(dir).map_err(|_| E::Storage)?;
    if !meta.is_dir() || guard::linked(&meta) {
        return Err(E::Storage);
    }
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let file = dir.join(format!("research.sqlite3{suffix}"));
        match fs::symlink_metadata(&file) {
            Ok(meta) => {
                if !meta.is_file() || guard::linked(&meta) {
                    return Err(E::Storage);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
                        return Err(E::Storage);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(E::Storage),
        }
    }
    Ok(())
}

fn open(path: &Path) -> Result<Connection> {
    secure_files(path)?;
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(1200))?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;
         PRAGMA synchronous=FULL; PRAGMA temp_store=MEMORY;",
    )?;
    Ok(db)
}

fn identity(db: &Connection) -> Result<(i64, i64)> {
    Ok((
        db.query_row("PRAGMA application_id", [], |r| r.get(0))?,
        db.query_row("PRAGMA user_version", [], |r| r.get(0))?,
    ))
}

pub(super) fn connect(path: &Path) -> Result<Connection> {
    let db = open(path)?;
    if identity(&db)? != (APP_ID, 1) {
        return Err(E::Storage);
    }
    Ok(db)
}

pub(super) fn initialize(root: &Path) -> Result<PathBuf> {
    if root.as_os_str().is_empty() {
        return Err(E::Storage);
    }
    let meta = fs::symlink_metadata(root).map_err(|_| E::Storage)?;
    if !meta.is_dir() || guard::linked(&meta) {
        return Err(E::Storage);
    }
    let path = root
        .canonicalize()
        .map_err(|_| E::Storage)?
        .join("research.sqlite3");
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(E::Storage),
    }
    let mut db = open(&path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match identity(&tx)? {
        (0, 0) => {
            if tx.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                r.get::<_, i64>(0)
            })? != 0
            {
                return Err(E::Storage);
            }
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "application_id", APP_ID)?;
            tx.pragma_update(None, "user_version", 1)?;
        }
        (APP_ID, 1) => (),
        _ => return Err(E::Storage),
    }
    validate_schema(&tx)?;
    #[cfg(windows)]
    super::credentials::upgrade(&tx)?;
    tx.commit()?;
    Ok(path)
}

fn validate_schema(db: &Connection) -> Result<()> {
    let count: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table'
           AND name IN ('providers','selection','research_runs','research_events')",
        [],
        |row| row.get(0),
    )?;
    if count != 4 {
        return Err(E::Storage);
    }
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Progress {
    pub roles: Vec<String>,
    pub excerpts: Vec<Excerpt>,
    pub usage: Usage,
}

impl Progress {
    pub(super) fn read(raw: &str, multi: bool, completed: bool) -> Result<Self> {
        if raw.len() > 8192 {
            return Err(E::Storage);
        }
        let value: Self = serde_json::from_str(raw).map_err(|_| E::Storage)?;
        let expected: &[&str] = if multi {
            &["delta", "alpha", "beta", "gamma"]
        } else {
            &["single"]
        };
        let count = value.roles.len();
        if count > expected.len()
            || completed != (count == expected.len())
            || !value.roles.iter().zip(expected).all(|(a, b)| a == *b)
            || value.excerpts.len() > 12
            || (multi && count >= 2) == value.excerpts.is_empty()
        {
            return Err(E::Storage);
        }
        Ok(value)
    }

    fn encode(&self) -> Result<String> {
        serde_json::to_string(self).map_err(|_| E::Storage)
    }

    /// Role names in a snapshot alone cannot authorize skipping review.
    /// Every persisted transition must agree with the ordered event stream,
    /// including stages completed in attempts preceding the most recent one.
    pub(super) fn verify_trace(&self, db: &Connection, id: &str) -> Result<()> {
        let mut query = db.prepare(
            "SELECT state,status FROM research_events WHERE run_id=?1 ORDER BY attempt,seq",
        )?;
        let mut rows = query.query([id])?;
        let mut expected = self.roles.iter().map(String::as_str);
        let mut authorized = false;
        while let Some(event) = rows.next()? {
            let state: String = event.get(0)?;
            let status: String = event.get(1)?;
            match (state.as_str(), status.as_str()) {
                ("running", "dispatch") => authorized = false,
                ("running", "authorized_local" | "authorized_remote") if !authorized => {
                    authorized = true
                }
                ("running", "delta" | "alpha" | "beta") => {
                    if (status != "delta") != authorized || expected.next() != Some(status.as_str())
                    {
                        return Err(E::Storage);
                    }
                    authorized = false;
                }
                ("completed", "success")
                    if authorized && matches!(expected.next(), Some("single" | "gamma")) =>
                {
                    authorized = false;
                }
                ("cancelled", "cancelled" | "expired") | ("failed", _) => authorized = false,
                _ => return Err(E::Storage),
            }
        }
        if expected.next().is_some() {
            return Err(E::Storage);
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub struct RunInfo {
    pub id: String,
    pub state: String,
    pub status: String,
    pub roles: Vec<String>,
    pub attempts: u32,
    pub updated: i64,
    pub duration_ms: u64,
    pub usage: Usage,
}

impl Research {
    pub fn health(&self) -> Result<()> {
        let db = connect(&self.db)?;
        validate_schema(&db)?;
        let check: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        let damaged: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM research_runs r
             WHERE NOT EXISTS(SELECT 1 FROM research_events e
               WHERE e.run_id=r.id AND e.attempt=r.attempts AND e.seq=r.seq
                     AND e.state=r.state AND e.status=r.status)
                OR r.seq+1 != (SELECT count(*) FROM research_events e
                   WHERE e.run_id=r.id AND e.attempt=r.attempts))",
            [],
            |r| r.get(0),
        )?;
        if check != "ok" || damaged {
            return Err(E::Storage);
        }
        Ok(())
    }

    pub fn runs(&self, workspace: &str, limit: usize) -> Result<Vec<RunInfo>> {
        if workspace.trim().is_empty() || !(1..=500).contains(&limit) {
            return Err(E::Input);
        }
        let db = connect(&self.db)?;
        let mut stmt = db.prepare(
            "SELECT id,state,status,snapshot,multi,attempts,updated,duration_ms
             FROM research_runs WHERE workspace=?1 ORDER BY updated DESC,rowid DESC LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![workspace, limit as i64])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let state: String = row.get(1)?;
            let snapshot =
                Progress::read(&row.get::<_, String>(3)?, row.get(4)?, state == "completed")?;
            snapshot.verify_trace(&db, &id)?;
            result.push(RunInfo {
                id,
                state,
                status: row.get(2)?,
                roles: snapshot.roles,
                attempts: row.get(5)?,
                updated: row.get(6)?,
                duration_ms: row.get(7)?,
                usage: snapshot.usage,
            });
        }
        Ok(result)
    }
}

pub(super) struct Run {
    db: PathBuf,
    pub id: String,
    pub progress: Progress,
    multi: bool,
    attempt: u32,
    seq: u32,
    started: Instant,
    finished: bool,
}

impl Run {
    pub fn begin(
        service: &Research,
        workspace: &str,
        question: &str,
        evidence: &[Evidence],
        profile: Option<&Profile>,
        options: &AskOptions,
    ) -> Result<Self> {
        let fingerprint = digest(&(
            "qa-v1",
            workspace,
            question,
            evidence,
            options.multi_agent,
            profile.map(|p| p.revision.as_str()),
        ))?;
        let mut db = connect(&service.db)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Recovery must not extend a damaged audit trail. Verify before
        // reclaiming an expired attempt, in the same transaction as the CAS.
        if options.resume {
            super::monitor::verify(&tx, workspace)?;
        }
        // HTTP deadline is at most 180s per stage. Reclaim a crashed owner
        // only after more than twice that interval without a checkpoint.
        let latest = tx
            .query_row(
                "SELECT id,state,snapshot,attempts,updated>=unixepoch()-420 FROM research_runs
             WHERE fingerprint=?1 AND workspace=?2 AND multi=?3 ORDER BY rowid DESC LIMIT 1",
                params![fingerprint, workspace, options.multi_agent],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, u32>(3)?,
                        r.get::<_, bool>(4)?,
                    ))
                },
            )
            .optional()?;
        if let Some((id, state, _, _, fresh)) = &latest
            && state == "running"
        {
            if *fresh {
                return Err(E::Busy);
            }
            tx.execute(
                "UPDATE research_runs SET state='cancelled',status='expired',
                            seq=seq+1,updated=unixepoch() WHERE id=?1",
                [id],
            )?;
            event(&tx, id)?;
        }
        let (id, attempt, progress) = if options.resume {
            let (id, state, raw, attempt, _) = latest.ok_or(E::NoCheckpoint)?;
            if state == "completed"
                || attempt > service.external.max_retries.unwrap_or(3)
                || attempt == u32::MAX
            {
                return Err(E::NoCheckpoint);
            }
            let progress = Progress::read(&raw, options.multi_agent, false)?;
            progress.verify_trace(&tx, &id)?;
            if !progress.excerpts.is_empty() {
                guard::quotes(&progress.excerpts, evidence).map_err(|_| E::Storage)?;
            }
            tx.execute(
                "UPDATE research_runs SET attempts=attempts+1,state='running',status='dispatch',
                        updated=unixepoch(),seq=0,duration_ms=0 WHERE id=?1",
                [&id],
            )?;
            (id, attempt + 1, progress)
        } else {
            let id = Uuid::new_v4().to_string();
            let progress = Progress::default();
            tx.execute(
                "INSERT INTO research_runs(id,workspace,fingerprint,multi,snapshot)
                 VALUES(?1,?2,?3,?4,?5)",
                params![
                    id,
                    workspace,
                    fingerprint,
                    options.multi_agent,
                    progress.encode()?
                ],
            )?;
            (id, 1, progress)
        };
        event(&tx, &id)?;
        tx.commit()?;
        Ok(Self {
            db: service.db.clone(),
            id,
            progress,
            multi: options.multi_agent,
            attempt,
            seq: 0,
            started: Instant::now(),
            finished: false,
        })
    }

    pub fn verify(&self, evidence: &[Evidence]) -> Result<()> {
        if !self.progress.excerpts.is_empty() {
            guard::quotes(&self.progress.excerpts, evidence).map_err(|_| E::Storage)?;
        }
        Ok(())
    }

    pub fn advance(&mut self, role: &str, excerpts: Vec<Excerpt>) -> Result<()> {
        self.progress.roles.push(role.to_owned());
        let old = std::mem::replace(&mut self.progress.excerpts, excerpts);
        if let Err(error) = self.record("running", role) {
            self.progress.roles.pop();
            self.progress.excerpts = old;
            return Err(error);
        }
        Ok(())
    }

    pub fn authorized(&mut self, remote: bool) -> Result<()> {
        self.record(
            "running",
            if remote {
                "authorized_remote"
            } else {
                "authorized_local"
            },
        )
    }

    fn record(&mut self, state: &str, status: &str) -> Result<()> {
        let mut db = connect(&self.db)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw = self.progress.encode()?;
        Progress::read(&raw, self.multi, state == "completed")?;
        let elapsed = self.started.elapsed().as_millis().min(i64::MAX as u128) as i64;
        let changed = tx.execute(
            "UPDATE research_runs SET state=?1,status=?2,snapshot=?3,seq=seq+1,
             updated=unixepoch(),duration_ms=?4 WHERE id=?5 AND attempts=?6 AND seq=?7 AND state='running'",
            params![state,status,raw,elapsed,self.id,self.attempt,self.seq])?;
        if changed != 1 {
            return Err(E::Storage);
        }
        event(&tx, &self.id)?;
        let verified: bool = tx.query_row(
            "SELECT count(*)=?3+2 AND max(seq)=?3+1
             FROM research_events WHERE run_id=?1 AND attempt=?2",
            params![self.id, self.attempt, self.seq],
            |r| r.get(0),
        )?;
        if !verified {
            return Err(E::Storage);
        }
        tx.commit()?;
        self.seq += 1;
        Ok(())
    }

    pub fn finalize(&mut self, status: &str) -> Result<()> {
        let state = match status {
            "success" => {
                self.progress
                    .roles
                    .push(if self.multi { "gamma" } else { "single" }.to_owned());
                "completed"
            }
            "cancelled" => "cancelled",
            _ => "failed",
        };
        let result = self.record(state, status);
        if result.is_err() && state == "completed" {
            self.progress.roles.pop();
        }
        self.finished = result.is_ok();
        result
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.finalize("cancelled");
        }
    }
}

fn event(tx: &Connection, id: &str) -> Result<()> {
    if tx.execute(
        "INSERT INTO research_events(run_id,attempt,seq,state,status,recorded,duration_ms)
         SELECT id,attempts,seq,state,status,updated,duration_ms FROM research_runs WHERE id=?1",
        [id],
    )? != 1
    {
        return Err(E::Storage);
    }
    Ok(())
}
