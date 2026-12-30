//! Extend a verified legacy turn only after proving its original boundary.
use super::*;

pub(super) async fn read(
    store: &impl ReadPort,
    agent: &Agent,
    previous: &AgentResponseLogWindow,
    allow_advance: bool,
) -> Result<Option<AgentResponseCapture<AgentResponseLogWindow>>, SandboxStoreError> {
    if !store.bounded_response_reads() {
        return Ok(None);
    }
    let Some(turn) = previous.turn_sequence else {
        return Ok(None);
    };
    let Some(tail) = previous.entries.last() else {
        return Ok(None);
    };
    if turn == 0
        || tail.seq < turn
        || tail.seq > previous.through
        || tail.agent_id != agent.id
        || previous.through >= agent.conversation.last_seq
    {
        return Err(SandboxStoreError::SequenceConflict);
    }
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
            .read_bounded(
                &agent.id,
                tail.seq - 1,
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
    if !head.has_integrity_proof() {
        return Ok(None);
    }
    let closed = tail.seq > turn && matches!(tail.kind, AgentLogKind::TurnStarted { .. });
    let through = if closed {
        tail.seq
    } else {
        let bound = head.last_seq().min(turn.saturating_add(MAX_ENTRIES - 1));
        if tail.seq > bound {
            return Ok(None);
        }
        let next = boundary::next_turn(store, &agent.id, tail.seq, bound, &mut session).await?;
        if next.is_none() && bound != head.last_seq() {
            return Ok(None);
        }
        next.unwrap_or(bound)
    };
    let Some(suffix) = store
        .read_bounded(
            &agent.id,
            tail.seq - 1,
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
        store.log_document(entry).and_then(|row| {
            row.to_vec()
                .map(|bytes| total.saturating_add(bytes.len()))
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        })
    })?;
    if entries.len() > MAX_ENTRIES as usize || bytes > MAX_BYTES {
        return Ok(None);
    }
    Ok(Some(AgentResponseCapture {
        source: AgentResponseLogWindow {
            through: head.last_seq(),
            turn_sequence: Some(turn),
            entries,
        },
        advanced: advanced.then_some(captured),
    }))
}
