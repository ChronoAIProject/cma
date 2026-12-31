//! Proof that the initial AddWorktree lease had an empty write-ahead journal.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Agent;
use mongodb::bson::{Bson, Document};

use cma_kit_mongo::signed;

pub mod rules;
use rules::{
    initial_claim_history_matches, initial_claim_lease_matches, initial_claim_work_is_empty,
    InitialLease, InitialWork,
};

const FIELD: &str = "initial_add_worktree_claim_revision";

// formal: core — Stamp the original Agent revision only when the current and retained claim evidence both qualify. | initial_worktree_claim::rules::initial_claim_history_matches
pub fn fields(
    claimed: &Agent,
    previous: Option<&Document>,
    mut fields: Document,
) -> Result<Document, SandboxStoreError> {
    let qualifies = match previous {
        Some(row) => unused_initial_claim(claimed) && retained_initial_claim(row),
        None => false,
    };
    if qualifies {
        fields.insert(
            FIELD,
            signed(claimed.revision, "initial AddWorktree claim revision")
                .map_err(SandboxStoreError::Corrupt)?,
        );
    }
    Ok(fields)
}

// formal: core — Carry the signed next fence, BSON null tag and exact journal lengths. | initial_worktree_claim::rules::initial_claim_history_matches
fn retained_initial_claim(row: &Document) -> bool {
    let work = row
        .get_document("record")
        .and_then(|record| record.get_document("work"))
        .ok();
    initial_claim_history_matches(
        row.get_i64("work_next_fence").ok(),
        matches!(row.get("work_lease_fence"), Some(Bson::Null)),
        work.and_then(|work| work.get_array("receipts").ok())
            .map(Vec::len),
        work.and_then(|work| work.get_array("cleanup_debt").ok())
            .map(Vec::len),
    )
}

// formal: core — Project the Agent and lease observations into the initial claim and empty work rules. | initial_worktree_claim::rules::initial_claim_lease_matches
fn unused_initial_claim(agent: &Agent) -> bool {
    // Old readers ignore the top-level proof. A revision change, including a
    // committed AddWorktree intent, invalidates it without a second write.
    let lease = agent.operation_lease().map(|lease| InitialLease {
        kind: lease.op_kind,
        phase: lease.phase,
        fence: lease.op_fence,
        origin: lease.originating_fence(),
    });
    initial_claim_lease_matches(agent.status, lease, agent.operation_fence())
        && initial_claim_work_is_empty(InitialWork {
            attempts: agent.work.attempts,
            cleanup_not_before: agent.work.cleanup_not_before.is_some(),
            cleanup_debt: agent.work.cleanup_debt.len(),
            receipts: agent.work.receipts.len(),
            original_open: agent.work.original_open.is_some(),
            resolved_skills: agent.work.resolved_skills.is_some(),
            warm_conversation: agent.work.warm_conversation_id.is_some(),
            live_skills: agent.work.live_skills.len(),
            pre_restart_command: agent.work.pre_restart_command_order.is_some(),
            worktree_recoveries: agent.work.worktree_recoveries.len(),
            requested_stop: agent.requested_stop_reason.is_some(),
            failed: agent.failure.is_some(),
            ready: agent.ready_at.is_some(),
            conversation: agent.conversation.conversation_id.is_some(),
            runtime_generation: agent.conversation.runtime_generation.is_some(),
            conversation_operation: agent.conversation.operation.is_some(),
            active_turn: agent.conversation.active_turn.is_some(),
            turn_timeout: agent.conversation.turn_timeout.is_some(),
            queued_messages: agent.conversation.queued_messages.len(),
        })
}
