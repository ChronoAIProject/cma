//! Extend a verified legacy turn only after proving its original boundary.
use super::*;
use crate::{
    segment_response_suffix::rules::{
        append_encoded_size, suffix_admission, suffix_range, within_budget, SuffixAdmission,
        SuffixRange,
    },
    segment_response_window::rules::response_window_end,
};

// formal: blocked — Execute the planned suffix on one snapshot session. | MongoDB ClientSession, BSON encoding and the certified Log port | Decided by suffix_admission, suffix_range, append_encoded_size and within_budget in segment_response_suffix::rules, and by segment_response_window::rules::response_window_end. | segment_response_suffix::a_suffix_reads_the_next_turn_and_then_its_own_interval
pub(super) async fn read(
    store: &impl ReadPort,
    agent: &Agent,
    previous: &AgentResponseLogWindow,
    allow_advance: bool,
) -> Result<Option<AgentResponseCapture<AgentResponseLogWindow>>, SandboxStoreError> {
    let (turn, after, tail) = match suffix_admission(
        store.bounded_response_reads(),
        previous.turn_sequence,
        previous
            .entries
            .last()
            .map(|tail| (tail.agent_id.as_str(), tail.seq, tail)),
        previous.through,
        agent.id.as_str(),
        agent.conversation.last_seq,
    ) {
        SuffixAdmission::Skip => return Ok(None),
        SuffixAdmission::Conflict => return Err(SandboxStoreError::SequenceConflict),
        SuffixAdmission::Extend { turn, after, tail } => (turn, after, tail),
    };
    let mut session = store
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let (head, captured) = store.response_head(&agent.id, &mut session).await?;
    if head.last_seq() != agent.conversation.last_seq
        && head.has_integrity_proof()
        && advance::may_have_advanced(agent, &captured, Some(turn))
    {
        let retained = store
            .read_bounded(&agent.id, after, tail.seq, &head, &mut session, MAX_BYTES)
            .await?;
        if retained.as_deref() != Some(std::slice::from_ref(tail)) {
            return Err(SandboxStoreError::Corrupt(
                "retained output boundary changed".into(),
            ));
        }
    }
    let advanced = advance::check_legacy(
        store,
        agent,
        &captured,
        &head,
        Some(turn),
        &mut session,
        allow_advance,
    )
    .await?;
    if !head.has_integrity_proof() {
        return Ok(None);
    }
    let last = head.last_seq();
    let through = match suffix_range(
        turn,
        tail.seq,
        matches!(tail.kind, AgentLogKind::TurnStarted { .. }),
        last,
        MAX_ENTRIES - 1,
    ) {
        SuffixRange::Closed(through) => through,
        SuffixRange::Fallback => return Ok(None),
        SuffixRange::Lookup(bound) => {
            let next = boundary::next_turn(store, &agent.id, tail.seq, bound, &mut session).await?;
            let Some(through) = response_window_end(next, bound, last) else {
                return Ok(None);
            };
            through
        }
    };
    let Some(suffix) = store
        .read_bounded(&agent.id, after, through, &head, &mut session, MAX_BYTES)
        .await?
    else {
        return Ok(None);
    };
    if suffix.first() != Some(tail) {
        return Err(SandboxStoreError::Corrupt(
            "retained output boundary changed".into(),
        ));
    }
    let mut entries = previous.entries.clone();
    entries.extend(suffix.into_iter().skip(1));
    let bytes = entries.iter().try_fold(0usize, |total, entry| {
        store.log_document(entry).and_then(|row| {
            row.to_vec()
                .map(|bytes| append_encoded_size(total, bytes.len()))
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        })
    })?;
    if !within_budget(entries.len(), bytes, MAX_ENTRIES as usize, MAX_BYTES) {
        return Ok(None);
    }
    Ok(Some(AgentResponseCapture {
        source: AgentResponseLogWindow {
            through: last,
            turn_sequence: Some(turn),
            entries,
        },
        advanced: advanced.then_some(captured),
    }))
}
