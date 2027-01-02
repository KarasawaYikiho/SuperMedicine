//! Ephemeral task-local progress. No model text, question, cursor or provider
//! credential is attached to the polling endpoint.
use super::{ResearchError as E, Result};
use serde::Serialize;
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Phase {
    Idle,
    Retrieving,
    Reviewing,
    Generating,
    Receiving,
    Compacting,
}

struct Active {
    workspace: String,
    instance: String,
    paper: Option<String>,
    phase: Phase,
}

#[derive(Clone, Default)]
pub(crate) struct Tracker(Arc<Mutex<HashMap<Uuid, Active>>>);

struct Request {
    tracker: Tracker,
    id: Uuid,
}

tokio::task_local! { static REQUEST: Request; }
struct Observer {
    events: mpsc::Sender<Phase>,
    phase: Cell<Phase>,
}

tokio::task_local! { static EVENTS: Observer; }

/// The HTTP body drives this future directly. Dropping it cancels the operation
/// as well as its progress registration. No worker survives a closed stream.
pub(crate) fn observe<T>(
    operation: impl Future<Output = T>,
) -> (impl Future<Output = T>, mpsc::Receiver<Phase>) {
    // At most six events are emitted. A stalled reader must never hold a grant
    // or a database transaction open while waiting to enqueue another phase.
    let (sender, receiver) = mpsc::channel(8);
    let observer = Observer {
        events: sender,
        phase: Cell::new(Phase::Idle),
    };
    (EVENTS.scope(observer, operation), receiver)
}

/// Polling alone does not opt a call into streaming. Compaction is a separate
/// maintenance call, even when it shares an interactive request's observer.
pub(super) fn interactive() -> bool {
    EVENTS
        .try_with(|observer| {
            !observer.events.is_closed()
                && matches!(observer.phase.get(), Phase::Generating | Phase::Reviewing)
        })
        .unwrap_or(false)
}

/// Only the final answer emits this transition. A chunk can be a keepalive
/// or metadata, so it carries no promise about the eventual text or outcome.
pub(super) fn receiving() {
    if EVENTS
        .try_with(|observer| matches!(observer.phase.get(), Phase::Generating))
        .unwrap_or(false)
    {
        set(Phase::Receiving);
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        if let Ok(mut active) = self.tracker.0.lock() {
            active.remove(&self.id);
        }
    }
}

pub(super) fn set(phase: Phase) {
    let _ = EVENTS.try_with(|observer| {
        observer.phase.set(phase);
        observer.events.try_send(phase)
    });
    let _ = REQUEST.try_with(|request| {
        if let Ok(mut active) = request.tracker.0.lock()
            && let Some(entry) = active.get_mut(&request.id)
        {
            entry.phase = phase;
        }
    });
}

fn parse_id(value: &str) -> Result<Uuid> {
    let id = Uuid::try_parse(value).map_err(|_| E::Input)?;
    if id.get_version_num() != 4 || id.to_string() != value {
        return Err(E::Input);
    }
    Ok(id)
}

impl Tracker {
    pub(crate) async fn track<T, Err: From<E>>(
        &self,
        id: Option<&str>,
        workspace: &str,
        instance: &str,
        paper: Option<&str>,
        operation: impl Future<Output = std::result::Result<T, Err>>,
    ) -> std::result::Result<T, Err> {
        let Some(value) = id else {
            return operation.await;
        };
        let id = parse_id(value)?;
        {
            let mut active = self.0.lock().map_err(|_| E::Storage)?;
            if active.len() >= 128 || active.contains_key(&id) {
                return Err(E::Busy.into());
            }
            active.insert(
                id,
                Active {
                    workspace: workspace.into(),
                    instance: instance.into(),
                    paper: paper.map(str::to_owned),
                    phase: Phase::Retrieving,
                },
            );
        }
        // Dropping this future on disconnect also drops the registration.
        REQUEST
            .scope(
                Request {
                    tracker: self.clone(),
                    id,
                },
                async {
                    set(Phase::Retrieving);
                    operation.await
                },
            )
            .await
    }

    pub(crate) fn read(
        &self,
        value: &str,
        workspace: &str,
        instance: &str,
        paper: Option<&str>,
    ) -> Result<Phase> {
        let id = parse_id(value)?;
        let active = self.0.lock().map_err(|_| E::Storage)?;
        Ok(active
            .get(&id)
            .filter(|entry| {
                entry.workspace == workspace
                    && entry.instance == instance
                    && entry.paper.as_deref() == paper
            })
            .map_or(Phase::Idle, |entry| entry.phase))
    }
}
