//! Proof that the initial AddWorktree lease had an empty write-ahead journal.

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentStatus};
use mongodb::bson::{Bson, Document};

use super::agents::agent_replacement_fields;
use super::sandbox_mongo::signed;

const FIELD: &str = "initial_add_worktree_claim_revision";

pub(super) fn fields(
    claimed: &Agent,
    previous: Option<&Document>,
) -> Result<Document, SandboxStoreError> {
    let mut fields = agent_replacement_fields(claimed)?;
    if unused_initial_claim(claimed)
        && previous.is_some_and(|row| {
            row.get_i64("work_next_fence").ok() == Some(1)
                && row.get("work_lease_fence") == Some(&Bson::Null)
                && has_explicit_empty_journal(row)
        })
    {
        fields.insert(
            FIELD,
            signed(claimed.revision, "initial AddWorktree claim revision")
                .map_err(SandboxStoreError::Corrupt)?,
        );
    }
    Ok(fields)
}

pub(super) fn proves_unused_claim(row: &Document, agent: &Agent) -> bool {
    unused_initial_claim(agent)
        && has_explicit_empty_journal(row)
        && row
            .get_i64(FIELD)
            .ok()
            .zip(i64::try_from(agent.revision).ok())
            .is_some_and(|(proved, current)| proved == current)
}

fn has_explicit_empty_journal(row: &Document) -> bool {
    row.get_document("record")
        .and_then(|record| record.get_document("work"))
        .is_ok_and(|work| {
            ["receipts", "cleanup_debt"]
                .into_iter()
                .all(|field| work.get_array(field).is_ok_and(Vec::is_empty))
        })
}

fn unused_initial_claim(agent: &Agent) -> bool {
    // Old readers ignore the top-level proof. A revision change, including a
    // committed AddWorktree intent, invalidates it without a second write.
    agent.status == AgentStatus::Starting
        && agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence == 1
                && lease.originating_fence() == 1
                && agent.operation_fence() == 1
        })
        && agent.work.attempts == 0
        && agent.work.cleanup_not_before.is_none()
        && agent.work.cleanup_debt.is_empty()
        && agent.work.receipts.is_empty()
        && agent.work.original_open.is_none()
        && agent.work.resolved_skills.is_none()
        && agent.work.warm_conversation_id.is_none()
        && agent.work.live_skills.is_empty()
        && agent.work.pre_restart_command_order.is_none()
        && agent.work.worktree_recoveries.is_empty()
        && agent.requested_stop_reason.is_none()
        && agent.failure.is_none()
        && agent.ready_at.is_none()
        && agent.conversation.conversation_id.is_none()
        && agent.conversation.runtime_generation.is_none()
        && agent.conversation.operation.is_none()
        && agent.conversation.active_turn.is_none()
        && agent.conversation.turn_timeout.is_none()
        && agent.conversation.queued_messages.is_empty()
}
