//! Decide whether a repeated checkpoint may answer with what is already stored.

use layer2_core::sandbox::{
    store::{AgentMessageCheckpoint, SandboxStoreError},
    Agent, AgentStatus, AgentUpdateOutcome,
};
use mongodb::bson::{doc, Bson, Document};

use crate::{
    agent_log_segments::conversation::ReplayAuthority, conversation_checkpoint_storage::LEASE_FIELD,
};

pub mod readback;
#[doc(hidden)]
pub mod rules;
use rules::{
    anchor_reached, checkpoint_answer, lease_to_record, record_of_update, replay_lease_holds,
    replay_position_holds, replayable_status, replayed_agent_unchanged, CurrentLease, ReplayAnswer,
    ReplayPosition, SameAgent, SameCheckpoint,
};

/// The lease that was recorded with exactly this update. It may be an explicit null.
// formal: core — Take the recorded lease only from the record of this update. | BSON document | A row without a record, or with the record of another update, has none. | checkpoint_replay_authority::rules::record_of_update
fn recorded_lease<'a>(row: &'a Document, update_id: &str) -> Option<&'a Bson> {
    let record = row.get_document(LEASE_FIELD).ok()?;
    if !record_of_update(record.get_str("update_id").ok(), update_id) {
        return None;
    }
    record.get("lease")
}

/// The lease record of this update. A repeated write keeps the lease of the first one.
// formal: core — Keep the recorded lease of this update, otherwise take the lease of the row. | BSON document | A row without any lease records an explicit null. | checkpoint_replay_authority::rules::lease_to_record
pub fn checkpoint_lease_record(row: &Document, update_id: &str) -> Document {
    let lease = lease_to_record(recorded_lease(row, update_id), row.get("op_lease"));
    doc! {"update_id": update_id, "lease": lease.unwrap_or(&Bson::Null)}
}

// formal: blocked — Name the lease that the Agent has now. | BSON value | A settled operation keeps one field, its fence. Every value of another form is another lease. Decided by checkpoint_replay_authority::rules::replay_lease_holds. | checkpoint_replay_authority::a_settled_lease_has_only_its_fence
pub fn current_lease(lease: &Bson) -> CurrentLease {
    let Bson::Document(lease) = lease else {
        return if matches!(lease, Bson::Null) {
            CurrentLease::Absent
        } else {
            CurrentLease::Other
        };
    };
    let fence = match lease.get("op_fence") {
        Some(Bson::Int64(fence)) if lease.len() == 1 => u64::try_from(*fence).ok(),
        Some(Bson::Int32(fence)) if lease.len() == 1 => u64::try_from(*fence).ok(),
        _ => None,
    };
    fence.map_or(CurrentLease::Other, CurrentLease::Settled)
}

/// Refuse a repeated checkpoint whose Agent, lease or position is no longer the one of its first write.
// formal: core — Require the same lease, the same Agent, a status that may answer, and the stored position. | BSON document and Layer 2 types | Every refusal is a conflict, so the order does not show. Also decided by checkpoint_replay_authority::rules::replayed_agent_unchanged, checkpoint_replay_authority::rules::replayable_status, checkpoint_replay_authority::rules::replay_position_holds. | checkpoint_replay_authority::rules::replay_lease_holds
pub fn require_checkpoint_replay(
    authority: ReplayAuthority<'_>,
    actual: &Agent,
    row: &Document,
    saved: &AgentMessageCheckpoint,
    request: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    let expected = authority.expected;
    let lease = row.get("op_lease").unwrap_or(&Bson::Null);
    if !replay_lease_holds(
        recorded_lease(row, &saved.update_id).map(|recorded| recorded == lease),
        current_lease(lease),
        expected.operation_fence(),
        expected.operation_lease().is_some(),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let (talk, now) = (&expected.conversation, &actual.conversation);
    if !replayed_agent_unchanged(SameAgent {
        id: expected.id == actual.id,
        created_at: expected.created_at == actual.created_at,
        creation_key: expected.creation_key == actual.creation_key,
        creation_fingerprint: expected.creation_fingerprint == actual.creation_fingerprint,
        next_fence: expected.work.next_fence == actual.work.next_fence,
        status: expected.status == actual.status,
        stop_reason: expected.requested_stop_reason == actual.requested_stop_reason,
        conversation: talk.conversation_id == now.conversation_id,
        generation: talk.runtime_generation == now.runtime_generation,
        turn_timeout: talk.turn_timeout == now.turn_timeout,
        active_turn: talk.active_turn == now.active_turn,
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    let failed = actual.status == AgentStatus::Failed;
    if !replayable_status(actual.status.is_live(), failed, authority.capacity) {
        return Err(SandboxStoreError::Conflict);
    }
    let repaired = || saved.reanchored(actual).as_ref() == Some(request);
    if !replay_position_holds(ReplayPosition {
        stored: saved.matches(actual),
        repaired: authority.repair_anchor.then(repaired),
        closes_turn: request.outcome.turn_closed,
        timeout_blocks: now
            .turn_timeout
            .as_ref()
            .is_some_and(|timeout| timeout.blocks_dispatch()),
        after: request.after_seq,
        last: now.last_seq,
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

/// The stored outcome of this update, if it is stored.
// formal: core — Answer with the stored outcome only for the same update with the same content. | Layer 2 checkpoint | Another content under the same update is a conflict. | checkpoint_replay_authority::rules::checkpoint_answer
pub fn replay(
    stored: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
    let same = stored.map(|stored| SameCheckpoint {
        update: stored.update_id == next.update_id,
        fingerprint: stored.update_fingerprint == next.update_fingerprint,
        conversation: stored.native_conversation_id == next.native_conversation_id,
        generation: stored.runtime_generation == next.runtime_generation,
        active_turn: stored.active_turn == next.active_turn,
        output: stored.output == next.output,
        outcome: stored.outcome == next.outcome,
    });
    match (checkpoint_answer(same), stored) {
        (ReplayAnswer::New, _) => Ok(None),
        (ReplayAnswer::Recorded, Some(stored)) => Ok(Some(stored.outcome.clone())),
        _ => Err(SandboxStoreError::Conflict),
    }
}

/// The stored outcome of this update. A repair of its position is answered only by a checkpoint that stands there.
// formal: core — Give no answer before the stored checkpoint has reached the position that the repair asks for. | Layer 2 checkpoint | An update without a repair is answered at every position. | checkpoint_replay_authority::rules::anchor_reached
pub fn replay_at_anchor(
    stored: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
    require_anchor: bool,
) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
    let position = stored.map(|stored| stored.after_seq);
    if !anchor_reached(require_anchor, position, next.after_seq) {
        return Ok(None);
    }
    replay(stored, next)
}
