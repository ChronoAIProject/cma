//! Extend a verified legacy turn only after proving its original boundary.
use super::*;
use cma_core_store::segment_response_suffix::rules::{
    suffix_admission, suffix_boundary, suffix_range, within_budget, SuffixAdmission, SuffixRange,
};

pub(super) async fn read(
    store: &MongoSandboxStore,
    agent: &Agent,
    previous: &AgentResponseLogWindow,
    allow_advance: bool,
) -> Result<Option<AgentResponseCapture<AgentResponseLogWindow>>, SandboxStoreError> {
    let retained = previous
        .entries
        .last()
        .map(|tail| (tail.agent_id.as_str(), tail.seq, tail));
    let (turn, after, tail) = match suffix_admission(
        store.bounded_response_reads,
        previous.turn_sequence,
        retained,
        previous.through,
        agent.id.as_str(),
        agent.conversation.last_seq,
    ) {
        SuffixAdmission::Skip => return Ok(None),
        SuffixAdmission::Conflict => return Err(SandboxStoreError::SequenceConflict),
        SuffixAdmission::Extend { turn, after, tail } => (turn, after, tail),
    };
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let (head, captured) = read_response_head(store, &agent.id, &mut session).await?;
    if head.last_seq != agent.conversation.last_seq
        && head.trusted
        && advance::may_have_advanced(agent, &captured, Some(turn))
    {
        let retained = read_bounded(
            store,
            &agent.id,
            after,
            tail.seq,
            &head,
            &mut session,
            MAX_BYTES,
        )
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
    if !head.trusted {
        return Ok(None);
    }
    let through = match suffix_range(
        turn,
        tail.seq,
        matches!(tail.kind, AgentLogKind::TurnStarted { .. }),
        head.last_seq,
        MAX_ENTRIES - 1,
    ) {
        SuffixRange::Closed(bound) => bound,
        SuffixRange::Fallback => return Ok(None),
        SuffixRange::Lookup(bound) => {
            let next = boundary::next_turn(store, &agent.id, tail.seq, bound, &mut session).await?;
            let Some(through) = suffix_boundary(next, bound, head.last_seq) else {
                return Ok(None);
            };
            through
        }
    };
    let Some(suffix) = read_bounded(
        store,
        &agent.id,
        after,
        through,
        &head,
        &mut session,
        MAX_BYTES,
    )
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
        crate::store::agent_log::log_document(entry).and_then(|row| {
            row.to_vec()
                .map(|bytes| total.saturating_add(bytes.len()))
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        })
    })?;
    if !within_budget(entries.len(), bytes, MAX_ENTRIES as usize, MAX_BYTES) {
        return Ok(None);
    }
    Ok(Some(AgentResponseCapture {
        source: AgentResponseLogWindow {
            through: head.last_seq,
            turn_sequence: Some(turn),
            entries,
        },
        advanced: advanced.then_some(captured),
    }))
}
