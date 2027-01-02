//! Validated snapshot reads for conversation projections.
use cma_core_store::{
    agent_log_reads::integrity::read_head, conversation_pending_approvals as core,
};

use super::*;

// formal: blocked — Resolve the snapshot head and execute the bounded read or complete lineage scan. | MongoDB driver | Decided by the suffix and projection rules of cma_core_store::conversation_pending_approvals. | store::sandbox_mongo_integration_tests::agent_log_read_tests::bounded_window_tests::prepared::approvals::approval_suffix_stays_in_the_captured_snapshot_after_resolution
pub(in crate::store) async fn pending_approvals_snapshot(
    store: &MongoSandboxStore,
    id: &AgentId,
    session: &mut mongodb::ClientSession,
    standalone_snapshot: bool,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    use crate::store::agent_log_integrity::scan_collection;
    let (head, _) = read_head(store.logs(), id, session, None, standalone_snapshot)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    let head = &head;
    core::pending_with(
        session,
        core::ApprovalHead {
            bounded_reads: store.bounded_approval_reads,
            verified_prefix: head.prefix_proved,
            segmented: head.segmented.is_some(),
            last: head.last_seq,
        },
        |session, suffix| async move {
            let entries = crate::store::agent_log_reads::read_bounded(
                store.logs(),
                id,
                suffix.after,
                suffix.through,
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
            // A read cannot audit, quarantine or repair.
            let mut pending = PendingAgentApprovals::default();
            scan_collection(
                ScanCaller::PublicWindowPrefix,
                &store.agent_log,
                id,
                through,
                session,
                crate::store::agent_log_integrity::ScanOptions::new(
                    standalone_snapshot,
                    store.scan_cooperation,
                ),
                |entry| {
                    head.validate_lineage(&entry)?;
                    pending.observe(&entry);
                    Ok(())
                },
            )
            .await
            .map_err(|error| snapshot_error(error.into()))?;
            Ok(pending.into_entries())
        },
    )
    .await
}

impl MongoSandboxStore {
    pub(crate) fn with_bounded_approval_reads(mut self, enabled: bool) -> Self {
        self.bounded_approval_reads = enabled;
        self
    }
}

pub(super) async fn snapshot_session(
    store: &MongoSandboxStore,
    snapshot_time: Option<mongodb::bson::Timestamp>,
) -> Result<mongodb::ClientSession, SandboxStoreError> {
    core::snapshot_session(&store.client, snapshot_time)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
}

pub(super) fn snapshot_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
    }
}
