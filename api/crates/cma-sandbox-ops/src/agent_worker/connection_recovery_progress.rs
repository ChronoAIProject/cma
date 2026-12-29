//! Revalidate the retained prompt before publishing a reconnected receiver.
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::AgentConnectionRecoveryCandidate, Agent, AgentStatus,
    FirstMessageDelivery,
};

// formal: blocked — Exact legacy Agent, conversation, custody and first-dispatch equality with proved nonregressing revisions | worker_and_reconciliation_rules_preserve_refusal_precedence
pub fn same_recovery_observation(observed: &Agent, current: &Agent) -> bool {
    let original = &observed.conversation;
    let latest = &current.conversation;
    current.id == observed.id
        && current.owner == observed.owner
        && current.created_at == observed.created_at
        && crate::operation_rules::observation_progress(
            (observed.revision, original.last_seq),
            (current.revision, latest.last_seq),
        )
        && latest.conversation_id == original.conversation_id
        && latest.runtime_generation == original.runtime_generation
        && latest.active_turn == original.active_turn
        && latest.settings == original.settings
        && current.operation_fence() == observed.operation_fence()
        && same_turn_custody(observed.operation_lease(), current.operation_lease())
        && same_first_dispatch(observed, current)
        && AgentConnectionRecoveryCandidate::from_agent(current)
            .is_some_and(|candidate| candidate.recovery_eligible)
}

// formal: blocked — Legacy ActiveOpLease original fence, identity and renewal monotonicity | worker_and_reconciliation_rules_preserve_refusal_precedence
fn same_turn_custody(observed: Option<&ActiveOpLease>, current: Option<&ActiveOpLease>) -> bool {
    match (observed, current) {
        (None, None) => true,
        (Some(observed), Some(current)) => {
            current.op_id == observed.op_id
                && current.op_kind == observed.op_kind
                && current.op_fence == observed.op_fence
                && current.originating_fence() == observed.originating_fence()
                && current.owner_member == observed.owner_member
                && current.deadline_at_ms == observed.deadline_at_ms
                && current.phase == observed.phase
                && current.lease_until_ms >= observed.lease_until_ms
        }
        _ => false,
    }
}

// formal: blocked — Exact legacy prompt record and queued first-dispatch eligibility | worker_and_reconciliation_rules_preserve_refusal_precedence
fn same_first_dispatch(observed: &Agent, current: &Agent) -> bool {
    match (
        observed.conversation.first_message.as_ref(),
        current.conversation.first_message.as_ref(),
    ) {
        (None, None) => true,
        (None, Some(queued)) => {
            observed.status == AgentStatus::Ready
                && current.status == AgentStatus::Ready
                && observed.conversation.active_turn.is_none()
                && current.conversation.active_turn.is_none()
                && queued.state == FirstMessageDelivery::Queued
                && queued.attempt == 0
                && queued.recovery_generation == 0
                && queued.dispatch_generation == 0
                && queued.fence_sequence == 0
                && queued.turn_sequence.is_none()
                && queued.validate().is_ok()
        }
        (Some(observed), Some(current)) => {
            current.origin_key == observed.origin_key
                && current.text == observed.text
                && current.payload_sha256 == observed.payload_sha256
                && current.attempt == observed.attempt
                && current.recovery_generation == observed.recovery_generation
                && current.dispatch_generation == observed.dispatch_generation
                && current.fence_sequence == observed.fence_sequence
                && current.turn_sequence == observed.turn_sequence
        }
        _ => false,
    }
}
