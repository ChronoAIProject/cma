//! Settle admission companions and report confirmed Stop command counts.
use super::*;
use crate::store::agent_commands::records::{
    CommandCutoff, CommandSettlementCounts, CommandSettlementTarget, Interrupted,
};

pub(super) struct StopSettlement {
    pub(super) fence: u64,
    pub(super) counts: CommandSettlementCounts,
}

impl StopSettlement {
    pub(super) fn record(self, operation_id: &str) {
        tracing::info!(
            event = "agent_control_settlement",
            operation_id,
            op_fence = self.fence,
            admitted = self.counts.admitted,
            pending_startup = self.counts.pending_startup,
            queued = self.counts.queued,
            running = self.counts.running,
            "Confirmed Agent Stop command settlement"
        );
    }
}

pub(in crate::store) async fn settle_control_admission(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    current: &ControlSnapshot,
    next: &Agent,
    lease: &ActiveOpLease,
    request_at: &str,
    admitted_at: i64,
) -> Result<CommandSettlementCounts, ApplyError> {
    fence_control_lineage(store, current, &lease.op_id, tx).await?;
    let counts = store
        .settle_unfinished_by_status(
            tx,
            CommandSettlementTarget {
                previous_agent: &current.agent,
                op_id: &lease.op_id,
                op_fence: lease.op_fence,
            },
            CommandCutoff {
                event_cursor: next.conversation.last_seq,
                at: request_at,
            },
            Interrupted,
        )
        .await
        .map_err(|error| match error {
            crate::store::agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
            crate::store::agent_commands::ApplyError::Domain(error) => corrupt(error.to_string()),
        })?;
    if lease.op_kind == MajorOpKind::DeleteAgent {
        store
            .enqueue_agent_channel_unbind(tx, next, lease, admitted_at)
            .await
            .map_err(storage_error)?;
    }
    Ok(counts)
}
