//! Validate a trusted approval suffix or fall back to a complete snapshot read.

use mongodb::{bson::Timestamp, Client, ClientSession};

pub mod rules;

use rules::{projection, suffix, Projection, Suffix};

#[derive(Clone, Copy)]
pub struct ApprovalHead {
    pub bounded_reads: bool,
    pub trusted: bool,
    pub segmented: bool,
    pub last: u64,
}

// formal: core — Run the bounded suffix read only when it can prove a reset, then preserve complete validation as fallback. | conversation_pending_approvals::rules::suffix | conversation_pending_approvals::rules::projection
pub async fn pending_with<P, T, E>(
    port: &mut P,
    head: ApprovalHead,
    read_suffix: impl AsyncFnOnce(&mut P, Suffix) -> Result<Option<T>, E>,
    read_prefix: impl AsyncFnOnce(&mut P, u64) -> Result<T, E>,
) -> Result<T, E> {
    let suffix = match suffix(head.bounded_reads, head.trusted, head.segmented, head.last) {
        Some(plan) => read_suffix(port, plan).await?,
        None => None,
    };
    match projection(suffix, head.last) {
        Projection::Complete(pending) => Ok(pending),
        Projection::ReadPrefix(through) => read_prefix(port, through).await,
    }
}

// formal: blocked — mongodb::Client::start_session selects the driver snapshot builder and its optional retained time.
pub async fn snapshot_session(
    client: &Client,
    snapshot_time: Option<Timestamp>,
) -> mongodb::error::Result<ClientSession> {
    let session = client.start_session().snapshot(true);
    match snapshot_time {
        Some(snapshot_time) => session.snapshot_time(snapshot_time),
        None => session,
    }
    .await
}
