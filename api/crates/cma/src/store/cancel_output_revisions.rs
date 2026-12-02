use layer2_core::sandbox::{Agent, AgentLogKind};
use mongodb::bson::{doc, Document};

const FIELD: &str = "agent_cancel_output_revisions_v1";

/// The earliest revision bridged by consecutive pure text commits for this
/// active Runtime turn. A regular Agent write makes the previous proof stale.
pub(super) fn floor(row: &Document, agent: &Agent, turn: u64) -> Option<u64> {
    let proof = row.get_document(FIELD).ok()?;
    let read = |field| u64::try_from(proof.get_i64(field).ok()?).ok();
    let first = read("from")?;
    (agent.conversation.active_turn == Some(turn)
        && read("turn") == Some(turn)
        && proof.get_str("agent_created_at").ok() == Some(agent.created_at.as_str())
        && read("generation") == agent.conversation.runtime_generation
        && agent.conversation.runtime_generation.is_some()
        && read("through") == Some(agent.revision)
        && (1..agent.revision).contains(&first))
    .then_some(first)
}

/// Write the proof in the transaction publishing the exact durable delta batch.
pub(super) fn record(
    row: &Document,
    before: &Agent,
    after: &Agent,
    logs: &[AgentLogKind],
    fields: &mut Document,
) {
    let (Some(turn), Some(generation)) = (
        before.conversation.active_turn,
        before.conversation.runtime_generation,
    ) else {
        return;
    };
    if logs.is_empty()
        || !logs.iter().all(|kind| matches!(kind, AgentLogKind::AgentMessageDelta { content, .. } if !content.is_empty()))
        || before.revision.checked_add(1) != Some(after.revision)
        || before.conversation.last_seq.checked_add(logs.len() as u64) != Some(after.conversation.last_seq)
    {
        return;
    }
    let mut normalized = before.clone();
    normalized.revision = after.revision;
    normalized.updated_at.clone_from(&after.updated_at);
    normalized.conversation.last_seq = after.conversation.last_seq;
    if normalized != *after {
        return;
    }
    let first = floor(row, before, turn).unwrap_or(before.revision);
    let (Ok(first), Ok(through), Ok(turn), Ok(generation)) = (
        i64::try_from(first),
        i64::try_from(after.revision),
        i64::try_from(turn),
        i64::try_from(generation),
    ) else {
        return;
    };
    fields.insert(
        FIELD,
        doc! {
            "from": first,
            "through": through,
            "turn": turn,
            "generation": generation,
            "agent_created_at": &before.created_at,
        },
    );
}
