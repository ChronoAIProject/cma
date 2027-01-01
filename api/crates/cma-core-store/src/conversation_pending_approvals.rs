//! Validate a trusted approval suffix or fall back to a complete snapshot read.

use std::future::Future;

use mongodb::{bson::Timestamp, Client, ClientSession};

pub mod rules;

use rules::{projection, suffix, Projection, Suffix};

#[derive(Clone, Copy)]
pub struct ApprovalHead {
    pub bounded_reads: bool,
    pub verified_prefix: bool,
    pub segmented: bool,
    pub last: u64,
}

// formal: core — Run the bounded suffix read only when it can prove a reset, then preserve complete validation as fallback. | Supplied asynchronous reads | A suffix that proves no reset leaves the complete read. | conversation_pending_approvals::rules::projection
pub async fn pending_with<P, T, E, Bounded, Complete>(
    port: P,
    head: ApprovalHead,
    read_suffix: impl FnOnce(P, Suffix) -> Bounded,
    read_prefix: impl FnOnce(P, u64) -> Complete,
) -> Result<T, E>
where
    Bounded: Future<Output = Result<(P, Option<T>), E>>,
    Complete: Future<Output = Result<T, E>>,
{
    let (port, suffix) = read_provable_suffix(port, head, read_suffix).await?;
    match projection(suffix, head.last) {
        Projection::Complete(pending) => Ok(pending),
        Projection::ReadPrefix(through) => read_prefix(port, through).await,
    }
}

// formal: core — Read the bounded suffix only when it can prove a reset. | Supplied asynchronous read | Without a plan the port returns unread. | conversation_pending_approvals::rules::suffix
async fn read_provable_suffix<P, T, E, Bounded>(
    port: P,
    head: ApprovalHead,
    read_suffix: impl FnOnce(P, Suffix) -> Bounded,
) -> Result<(P, Option<T>), E>
where
    Bounded: Future<Output = Result<(P, Option<T>), E>>,
{
    match suffix(
        head.bounded_reads,
        head.verified_prefix,
        head.segmented,
        head.last,
    ) {
        Some(plan) => read_suffix(port, plan).await,
        None => Ok((port, None)),
    }
}

// formal: blocked — mongodb::Client::start_session selects the driver snapshot builder and its optional retained time. | agent_titles::a_snapshot_session_keeps_the_exact_read_time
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
