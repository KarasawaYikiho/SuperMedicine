//! Ephemeral task-local progress. No model text, question, cursor or provider
//! credential is attached to the polling endpoint.
use super::{ResearchError as E, Result};
use serde::Serialize;
use std::{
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
tokio::task_local! { static EVENTS: mpsc::Sender<Phase>; }

/// The HTTP body drives this future directly. Dropping it cancels the operation
/// as well as its progress registration. No worker survives a closed stream.
pub(crate) fn observe<T>(
    operation: impl Future<Output = T>,
) -> (impl Future<Output = T>, mpsc::Receiver<Phase>) {
    // At most five events are emitted. A stalled reader must never hold a grant
    // or a database transaction open while waiting to enqueue another phase.
    let (sender, receiver) = mpsc::channel(8);
    (EVENTS.scope(sender, operation), receiver)
}

impl Drop for Request {
    fn drop(&mut self) {
        if let Ok(mut active) = self.tracker.0.lock() {
            active.remove(&self.id);
        }
    }
}

pub(super) fn set(phase: Phase) {
    let _ = EVENTS.try_with(|events| events.try_send(phase));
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
