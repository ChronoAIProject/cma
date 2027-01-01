//! Validate a trusted approval suffix or fall back to a complete snapshot read.

use std::future::Future;

use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, PendingAgentApprovals},
};
use mongodb::{bson::Timestamp, Client, ClientSession};

use crate::{
    agent_log_reads::{
        integrity::read_head, read_bounded, snapshot_session as log_snapshot, transaction_error,
    },
    agent_log_segments::{log_store::AgentLogs, read_observation::ReadPort},
    agent_log_storage::scan_telemetry::ScanCaller,
};

pub mod rules;

use rules::{projection, suffix, Projection, Suffix};

#[derive(Clone, Copy)]
pub struct ApprovalHead {
    pub bounded_reads: bool,
    pub verified_prefix: bool,
    pub segmented: bool,
    pub last: u64,
}

/// Read the approvals that still wait for an answer, in a snapshot of their own.
// formal: no decision — Open the snapshot and read in it.
pub async fn waiting_approvals<A: Sync, P: ReadPort>(
    logs: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    bounded_reads: bool,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let mut session = log_snapshot(logs).await?;
    pending_approvals(logs, agent_id, bounded_reads, &mut session, true).await
}

/// Read pending approvals in the caller's session. Set `standalone_snapshot` for a snapshot session outside a transaction.
// formal: blocked — Read the proven end of a long log when it shows a reset, and otherwise the whole log. | MongoDB driver and Layer 2 approvals | Decided by rules::suffix and rules::projection in pending_with. A read never audits, quarantines or repairs a log. | conversation_pending_approvals::waiting_approvals_are_read_from_the_whole_log
pub async fn pending_approvals<A: Sync, P: ReadPort>(
    logs: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    bounded_reads: bool,
    session: &mut ClientSession,
    standalone_snapshot: bool,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let (head, _) = read_head(logs, agent_id, session, None, standalone_snapshot)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    let head = &head;
    pending_with(
        session,
        ApprovalHead {
            bounded_reads,
            verified_prefix: head.prefix_proved,
            segmented: head.segmented.is_some(),
            last: head.last_seq,
        },
        |session, suffix| async move {
            let (after, through) = (suffix.after, suffix.through);
            let entries = read_bounded(
                logs,
                agent_id,
                after,
                through,
                head,
                &mut *session,
                suffix.bytes,
                standalone_snapshot,
            )
            .await?;
            let pending = entries
                .as_deref()
                .and_then(PendingAgentApprovals::from_reset_suffix);
            Ok((session, pending))
        },
        |session, through| async move {
            let mut pending = PendingAgentApprovals::default();
            let scan = logs.scan(
                ScanCaller::PublicWindowPrefix,
                (agent_id, through),
                session,
                (standalone_snapshot, false),
                |entry| {
                    head.validate_lineage(&entry)?;
                    pending.observe(&entry);
                    Ok(())
                },
            );
            scan.await.map_err(transaction_error)?;
            Ok(pending.into_entries())
        },
    )
    .await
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
