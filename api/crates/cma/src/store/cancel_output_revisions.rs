use layer2_core::sandbox::{Agent, AgentLogKind, AgentOperationDelivery, AgentOperationKind};
use mongodb::bson::{doc, Document};
use sha2::{Digest, Sha256};

const FIELD: &str = "agent_cancel_output_revisions_v1";

/// The earliest revision bridged by consecutive pure text commits for this
/// active Runtime turn. A regular Agent write makes the previous proof stale.
pub(super) fn floor(row: &Document, agent: &Agent, turn: u64) -> Option<u64> {
    let proof = runtime_observation(row, agent, FIELD)?;
    let read = |field| u64::try_from(proof.get_i64(field).ok()?).ok();
    let first = read("from")?;
    (agent.conversation.active_turn == Some(turn)
        && read("turn") == Some(turn)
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
    if logs.is_empty()
        || before.revision.checked_add(1) != Some(after.revision)
        || before.conversation.last_seq.checked_add(logs.len() as u64)
            != Some(after.conversation.last_seq)
    {
        return;
    }
    let mut normalized = before.clone();
    normalized.revision = after.revision;
    normalized.updated_at.clone_from(&after.updated_at);
    normalized.conversation.last_seq = after.conversation.last_seq;
    // The first output can confirm execution in the same commit. Reproduce
    // that exact transition before comparing the rest of the Agent.
    let output = match logs {
        [AgentLogKind::OperationDeliveryChanged {
            operation_sequence,
            operation: AgentOperationKind::SendMessage,
            state: AgentOperationDelivery::ExecutionObserved,
        }, output @ ..] => {
            let Some(operation) = normalized.conversation.operation.as_mut() else {
                return;
            };
            let Some(at) = after
                .conversation
                .operation
                .as_ref()
                .and_then(|next| next.execution_observed_at.as_ref())
            else {
                return;
            };
            if operation.sequence != *operation_sequence
                || operation.intent.kind() != AgentOperationKind::SendMessage
                || Some(operation.turn_sequence) != before.conversation.active_turn
                || Some(operation.runtime_generation) != before.conversation.runtime_generation
                || !matches!(
                    operation.state,
                    AgentOperationDelivery::DispatchFenced | AgentOperationDelivery::WriteConfirmed
                )
                || operation.mark_execution_observed(at.clone()).is_err()
            {
                return;
            }
            output
        }
        _ => logs,
    };
    // A usage observation changes an accounting checkpoint, not what an
    // Interrupt targets. Only accept the exact delta published by its fold.
    let same_state = if let [event @ AgentLogKind::UsageUpdated { .. }] = logs {
        normalized
            .conversation
            .observations
            .usage
            .clone_from(&after.conversation.observations.usage);
        normalized == *after && usage_progress(before, after).as_ref() == Some(event)
    } else {
        normalized == *after
    };
    record_presentation(row, before, after, output, fields, same_state);
    if !same_state || !logs.iter().all(|kind| matches!(kind, AgentLogKind::AgentMessageDelta { content, .. } if !content.is_empty())) {
        return;
    }
    let (Some(turn), Some(generation)) = (
        before.conversation.active_turn,
        before.conversation.runtime_generation,
    ) else {
        return;
    };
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

fn usage_progress(before: &Agent, after: &Agent) -> Option<AgentLogKind> {
    let usage = after.conversation.observations.usage.as_ref()?;
    let turn = usage.current_turn?;
    if after.conversation.active_turn != Some(turn.turn_sequence)
        || after.conversation.conversation_id.as_ref() != Some(&usage.conversation_id)
        || before
            .conversation
            .observations
            .usage
            .as_ref()
            .is_some_and(|old| {
                old == usage
                    || old.input_tokens > usage.input_tokens
                    || old.output_tokens > usage.output_tokens
                    || old.current_turn.is_some_and(|prev| {
                        prev.turn_sequence == turn.turn_sequence
                            && (prev.input_tokens > turn.input_tokens
                                || prev.output_tokens > turn.output_tokens)
                    })
            })
    {
        return None;
    }
    Some(AgentLogKind::UsageUpdated {
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        context_used: usage.context_used,
        context_window: usage.context_window,
        turn_sequence: Some(turn.turn_sequence),
        turn_input_tokens: turn.input_tokens,
        turn_output_tokens: turn.output_tokens,
    })
}

// Older AMs commit a definitive refusal by incrementing the ordinary admission
// fence. A wider proof must stop at that write, even if the Agent revision did
// not change. Keep the historical text-only proof readable by those AMs.
const PRESENTATION: &str = "agent_control_presentation_v1";
pub(super) const PRESENTATION_FENCE: &str = "agent_control_presentation_v1.admission_fence";

/// A successful withdrawal is a user intent boundary. Give controls read
/// afterwards a distinct version, without inserting a conversation event.
pub(super) fn withdrawal_update(row: &Document, agent: &Agent, replay: bool) -> Option<Document> {
    let mut increments = doc! { "agent_command_admission_fence": 1_i64 };
    let Some(turn) = agent.conversation.active_turn else {
        return Some(doc! { "$inc": increments });
    };
    if replay {
        if presentation_floor(row, agent, turn).is_some() {
            increments.insert(PRESENTATION_FENCE, 1_i64);
        }
        return Some(doc! { "$inc": increments });
    }
    let revision = i64::try_from(agent.revision).ok()?.checked_add(1)?;
    let fence = i64::try_from(super::agent_failure_pacing::command_generation(row)?)
        .ok()?
        .checked_add(1)?;
    let generation = i64::try_from(agent.conversation.runtime_generation?).ok()?;
    let turn = i64::try_from(turn).ok()?;
    let mut anchor = doc! {
        "from": revision, "through": revision, "turn": turn, "generation": generation,
        "agent_created_at": &agent.created_at, "admission_fence": fence,
    };
    if let Some(mode) = runtime_observation(row, agent, PRESENTATION)
        .and_then(|proof| proof.get_str("mode_digest").ok())
    {
        anchor.insert("mode_digest", mode);
    }
    Some(doc! { "$inc": increments, "$set": {
        "revision": revision, "record.revision": revision, PRESENTATION: anchor,
    }})
}

fn runtime_observation<'a>(row: &'a Document, agent: &Agent, field: &str) -> Option<&'a Document> {
    let proof = row.get_document(field).ok()?;
    (proof.get_str("agent_created_at").ok()? == agent.created_at
        && u64::try_from(proof.get_i64("generation").ok()?).ok()?
            == agent.conversation.runtime_generation?
        && u64::try_from(proof.get_i64("through").ok()?).ok()? == agent.revision)
        .then_some(proof)
}

/// Includes a single-revision anchor. Only earlier revisions in the returned
/// interval can bridge output. An exact, provisional inspection preserves the
/// anchor so output between inspection and reserve can still be proved.
pub(super) fn presentation_floor(row: &Document, agent: &Agent, turn: u64) -> Option<u64> {
    let proof = runtime_observation(row, agent, PRESENTATION)?;
    let read = |key| u64::try_from(proof.get_i64(key).ok()?).ok();
    let from = read("from")?;
    (agent.conversation.active_turn == Some(turn)
        && read("turn") == Some(turn)
        && (1..=agent.revision).contains(&from)
        && read("admission_fence")? == super::agent_failure_pacing::command_generation(row)?)
    .then_some(from)
}

fn record_presentation(
    row: &Document,
    before: &Agent,
    after: &Agent,
    logs: &[AgentLogKind],
    fields: &mut Document,
    same_state: bool,
) {
    use AgentLogKind::*;
    let (Some(generation), Some(fence)) = (
        after.conversation.runtime_generation,
        super::agent_failure_pacing::command_generation(row),
    ) else {
        return;
    };
    // A runtime mode can be reported before TurnStarted. Carry only its
    // observation across ordinary turn boundaries, never the admission range.
    let prior = runtime_observation(row, before, PRESENTATION).filter(|_| {
        before.conversation.runtime_generation == Some(generation)
            && before.conversation.conversation_id == after.conversation.conversation_id
            && before.conversation.settings == after.conversation.settings
    });
    let mut mode = prior
        .and_then(|proof| proof.get_str("mode_digest").ok())
        .map(str::to_owned);
    let mut presentation = same_state;
    // The recorder can flush a completed assistant message immediately before
    // a tool update. A flush followed by a new message delta is a new message
    // boundary and retains its original revision requirement.
    let output = match logs {
        [AgentMessage { .. }, tail @ ..]
            if !tail.is_empty()
                && !tail
                    .iter()
                    .any(|event| matches!(event, AgentMessageDelta { .. })) =>
        {
            tail
        }
        _ => logs,
    };
    for event in output {
        match event {
            UsageUpdated { .. } if logs.len() == 1 => {}
            AgentMessageDelta { content, .. } if !content.is_empty() => {}
            ToolCallStarted { .. }
            | ToolCallUpdated { .. }
            | ToolOutputReported { .. }
            | ToolExitCodeReported { .. } => {}
            ModeChanged { mode: reported } => {
                let digest = format!("{:x}", Sha256::digest(reported.as_bytes()));
                presentation &= mode.as_ref() == Some(&digest);
                mode = Some(digest);
            }
            TurnStarted { .. }
            | OwnerMessage { .. }
            | AgentMessage { .. }
            | TurnCompleted { .. }
            | TurnInterrupted { .. }
            | StatusChanged { .. }
            | OperationDeliveryChanged { .. }
            | FirstMessageChanged { .. }
            | UsageUpdated { .. }
            | Usage { .. } => presentation = false,
            _ => {
                presentation = false;
                mode = None;
            }
        }
    }
    let turn = after.conversation.active_turn;
    if turn.is_none() && mode.is_none() {
        return;
    }
    let from = turn
        .filter(|_| presentation)
        .and_then(|turn| presentation_floor(row, before, turn))
        .unwrap_or(after.revision);
    let mut proof = doc! {
        "from": from as i64, "through": after.revision as i64,
        "turn": turn.map(|value| value as i64), "generation": generation as i64,
        "agent_created_at": &after.created_at, "admission_fence": fence as i64,
    };
    if let Some(mode) = mode {
        proof.insert("mode_digest", mode);
    }
    fields.insert(PRESENTATION, proof);
}

/// Place a claimed Interrupt immediately after the same-Turn progress proved on
/// this transaction's Agent row. Ordinary publication still validates and
/// fences the resulting mutation and binds the command before commit.
pub(in crate::store) fn sequence_interrupt(
    row: &Document,
    current: &Agent,
    original: &layer2_core::sandbox::store::AgentConversationMutation,
) -> Option<Box<layer2_core::sandbox::store::AgentConversationMutation>> {
    use layer2_core::sandbox::{AgentOperationIntent, AgentStatus};

    if original.command_claim.is_none()
        || original.admission_guard.is_none()
        || original.expected_agent_revision >= current.revision
        || current.status != AgentStatus::Working
    {
        return None;
    }
    let [AgentLogKind::OperationDeliveryChanged {
        operation_sequence,
        operation: AgentOperationKind::Interrupt,
        state: AgentOperationDelivery::DispatchFenced,
    }] = original.agent_logs.as_slice()
    else {
        return None;
    };
    let operation = original.agent.conversation.operation.as_ref()?;
    if operation.intent != AgentOperationIntent::Interrupt
        || operation.sequence != *operation_sequence
        || original.expected_last_seq.checked_add(1)? != *operation_sequence
        || original.agent.conversation.last_seq != *operation_sequence
        || original.agent.revision != original.expected_agent_revision.checked_add(1)?
        || original.expected_last_seq >= current.conversation.last_seq
        || original.expected_agent_revision
            < floor(row, current, operation.turn_sequence)
                .into_iter()
                .chain(presentation_floor(row, current, operation.turn_sequence))
                .min()?
    {
        return None;
    }
    // Preserve every field other than those the original interrupt changes.
    let mut next = current.clone();
    next.revision = original.agent.revision;
    next.updated_at.clone_from(&original.agent.updated_at);
    next.conversation.last_seq = *operation_sequence;
    next.conversation.operation = Some(operation.clone());
    let mut mutation = Box::new(original.clone());
    if usage_progress(&original.agent, current).is_some()
        && presentation_floor(row, current, operation.turn_sequence)
            .is_some_and(|first| first <= original.expected_agent_revision)
    {
        mutation
            .agent
            .conversation
            .observations
            .usage
            .clone_from(&current.conversation.observations.usage);
    }
    if next != mutation.agent {
        return None;
    }
    let assigned = current.conversation.last_seq.checked_add(1)?;
    mutation.expected_agent_revision = current.revision;
    mutation.expected_last_seq = current.conversation.last_seq;
    mutation.agent.revision = current.revision.checked_add(1)?;
    mutation.agent.conversation.last_seq = assigned;
    mutation.agent.conversation.operation.as_mut()?.sequence = assigned;
    mutation.agent_logs[0] = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: assigned,
        operation: AgentOperationKind::Interrupt,
        state: AgentOperationDelivery::DispatchFenced,
    };
    Some(mutation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    use layer2_core::sandbox::RecordedToolOutput;

    fn publish(row: &mut Document, agent: &mut Agent, logs: Vec<AgentLogKind>) {
        let previous = agent.clone();
        agent.revision += 1;
        agent.conversation.last_seq += logs.len() as u64;
        let mut fields = Document::new();
        record(row, &previous, agent, &logs, &mut fields);
        row.extend(fields);
    }

    #[test]
    fn presentation_ranges_require_contiguous_authority_and_actual_mode() {
        let mut agent = ready_agent(&active_sandbox("sbx_presentation"), "agt_presentation");
        agent.conversation.active_turn = Some(7);
        agent.conversation.runtime_generation = Some(2);
        let mut row = Document::new();
        let mode = |name: &str| AgentLogKind::ModeChanged { mode: name.into() };
        let output = || AgentLogKind::ToolOutputReported {
            call_id: "tool".into(),
            output: RecordedToolOutput {
                text: "stdout".into(),
                truncated: false,
            },
        };
        let public_floor = |row: &Document, agent: &Agent| {
            presentation_floor(row, agent, 7).filter(|from| *from < agent.revision)
        };
        publish(&mut row, &mut agent, vec![mode("one")]);
        assert_eq!(public_floor(&row, &agent), None);
        let original = agent.revision;
        publish(&mut row, &mut agent, vec![output(), mode("one")]);
        assert_eq!(public_floor(&row, &agent), Some(original));
        assert_eq!(
            floor(&row, &agent, 7),
            None,
            "legacy readers must not widen their original text-only range"
        );
        for boundary in [
            mode("two"),
            AgentLogKind::ApprovalRequested {
                approval_id: "confirm".into(),
                action: None,
                detail: None,
                runtime_locator: None,
            },
            AgentLogKind::OwnerMessage {
                content: "new intent".into(),
            },
        ] {
            publish(&mut row, &mut agent, vec![boundary]);
            assert_eq!(public_floor(&row, &agent), None);
            let boundary_revision = agent.revision;
            publish(&mut row, &mut agent, vec![output()]);
            assert_eq!(public_floor(&row, &agent), Some(boundary_revision));
        }
        let mut idle = agent.clone();
        idle.conversation.active_turn = None;
        publish(&mut row, &mut idle, vec![mode("idle-mode")]);
        let mut started = idle.clone();
        started.revision += 1;
        started.conversation.last_seq += 1;
        started.conversation.active_turn = Some(7);
        let mut fields = Document::new();
        record(
            &row,
            &idle,
            &started,
            &[AgentLogKind::TurnStarted {
                turn_sequence: 7,
                model: None,
                origin_key: None,
            }],
            &mut fields,
        );
        row.extend(fields);
        assert_eq!(public_floor(&row, &started), None);
        let observed = started.revision;
        publish(
            &mut row,
            &mut started,
            vec![
                AgentLogKind::AgentMessage {
                    content: "progress".into(),
                },
                output(),
                mode("idle-mode"),
            ],
        );
        assert_eq!(public_floor(&row, &started), Some(observed));
        agent = started;
        let original_agent = agent.clone();
        agent.conversation.runtime_generation = Some(3);
        assert_eq!(public_floor(&row, &agent), None);
        agent = original_agent.clone();
        agent.conversation.active_turn = Some(8);
        assert_eq!(public_floor(&row, &agent), None);
        agent = original_agent.clone();
        agent.created_at = String::from("2030-01-01T00:00:00Z");
        assert_eq!(public_floor(&row, &agent), None);
        agent = original_agent;
        agent.revision += 1;
        assert_eq!(
            public_floor(&row, &agent),
            None,
            "a writer without a presentation record breaks continuity"
        );
    }
}

#[cfg(test)]
#[path = "claimed_interrupt_progress_tests.rs"]
mod claimed_interrupt_progress_tests;
