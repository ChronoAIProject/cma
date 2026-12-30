//! Qualify a retained checkpoint and carry forward its exact lease and outcome.

use layer2_core::sandbox::{
    store::{AgentMessageCheckpoint, SandboxStoreError},
    Agent, AgentStatus, AgentUpdateOutcome,
};
use mongodb::bson::{doc, Bson, Document};

pub mod rules;

use rules::{ExpectedIdentity, Identity, Lease, Replay, StoredIdentity};

pub const LEASE_FIELD: &str = "agent_message_checkpoint_lease";

// formal: core — Project the retained checkpoint evidence through the replay decision. | conversation_checkpoint_replay::rules::saved_lease
fn saved_checkpoint_lease<'a>(row: &'a Document, update_id: &str) -> Option<&'a Bson> {
    let saved = row
        .get_document(LEASE_FIELD)
        .ok()
        .and_then(|record| Some((record.get_str("update_id").ok()?, record.get("lease")?)));
    rules::saved_lease(update_id, saved)
}

// formal: core — Project the retained checkpoint evidence through the replay decision. | conversation_checkpoint_replay::rules::saved_lease
pub fn checkpoint_lease_record(row: &Document, update_id: &str) -> Document {
    let lease = saved_checkpoint_lease(row, update_id)
        .or_else(|| row.get("op_lease"))
        .unwrap_or(&Bson::Null);
    doc! {"update_id": update_id, "lease": lease}
}

#[derive(Clone, Copy)]
pub struct ReplayAuthority<'a> {
    pub expected: &'a Agent,
    pub capacity: bool,
    pub repair_anchor: bool,
}

// formal: core — Project the retained checkpoint evidence through the replay decision. | conversation_checkpoint_replay::rules::lease_matches
pub fn require_checkpoint_replay(
    authority: ReplayAuthority<'_>,
    actual: &Agent,
    row: &Document,
    saved: &AgentMessageCheckpoint,
    request: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    let expected = authority.expected;
    let current_lease = row.get("op_lease").unwrap_or(&Bson::Null);
    let lease = match saved_checkpoint_lease(row, &saved.update_id) {
        Some(saved_lease) => Lease::Retained(saved_lease == current_lease),
        None => match current_lease {
            Bson::Null => Lease::LegacyBlank,
            Bson::Document(settled) if settled.len() == 1 => {
                Lease::LegacySettled(match settled.get("op_fence") {
                    Some(Bson::Int64(fence)) => u64::try_from(*fence).ok(),
                    Some(Bson::Int32(fence)) => u64::try_from(*fence).ok(),
                    _ => None,
                })
            }
            _ => Lease::Invalid,
        },
    };
    if !rules::lease_matches(
        lease,
        expected.operation_fence(),
        expected.operation_lease().is_some(),
    ) || !rules::identity_matches(
        ExpectedIdentity(identity(expected)),
        StoredIdentity(identity(actual)),
    ) || expected.status != actual.status
        || !rules::status_allows(
            actual.status.is_live(),
            authority.capacity,
            actual.status == AgentStatus::Failed,
        )
        || expected.requested_stop_reason != actual.requested_stop_reason
        || expected.conversation.conversation_id != actual.conversation.conversation_id
        || expected.conversation.runtime_generation != actual.conversation.runtime_generation
        || expected.conversation.turn_timeout != actual.conversation.turn_timeout
        || expected.conversation.active_turn != actual.conversation.active_turn
        || !(saved.matches(actual)
            || (authority.repair_anchor && saved.reanchored(actual).as_ref() == Some(request)))
        || !rules::turn_allows(
            request.outcome.turn_closed,
            !request.outcome.turn_closed
                && actual
                    .conversation
                    .turn_timeout
                    .as_ref()
                    .is_some_and(|timeout| timeout.blocks_dispatch()),
            request.after_seq,
            actual.conversation.last_seq,
        )
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: no decision — Borrow the original Agent incarnation and next-fence fields.
fn identity(agent: &Agent) -> Identity<'_> {
    Identity {
        agent: agent.id.as_str(),
        created_at: &agent.created_at,
        creation_identity: &agent.creation_key,
        creation_fingerprint: &agent.creation_fingerprint,
        next_fence: agent.work.next_fence,
    }
}

// formal: core — Project the retained checkpoint evidence through the replay decision. | conversation_checkpoint_replay::rules::replay
pub fn replay(
    actual: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
    let recorded = actual.map(|saved| {
        let same = saved.update_id == next.update_id;
        let content = same
            && saved.update_fingerprint == next.update_fingerprint
            && saved.native_conversation_id == next.native_conversation_id
            && saved.runtime_generation == next.runtime_generation
            && saved.active_turn == next.active_turn
            && saved.output == next.output
            && saved.outcome == next.outcome;
        (same, content, &saved.outcome)
    });
    match rules::replay(recorded) {
        Replay::Exact(outcome) => Ok(Some(outcome.clone())),
        Replay::Conflict => Err(SandboxStoreError::Conflict),
        Replay::Missing => Ok(None),
    }
}

// formal: core — Project the retained checkpoint evidence through the replay decision. | conversation_checkpoint_replay::rules::anchor_allows
pub fn replay_at_anchor(
    actual: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
    require_anchor: bool,
) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
    if !rules::anchor_allows(
        require_anchor,
        actual.map(|value| value.after_seq),
        next.after_seq,
    ) {
        return Ok(None);
    }
    replay(actual, next)
}
