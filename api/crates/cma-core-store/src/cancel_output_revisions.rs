//! Keep the earlier revisions that a user control may still name after new output of its turn.
use layer2_core::sandbox::store::AgentConversationMutation;
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentOperationDelivery, AgentOperationIntent, AgentOperationKind,
    AgentOperationRecord, AgentUsageCheckpoint,
};
use mongodb::bson::{doc, Document};
use sha2::{Digest, Sha256};

use crate::agent_failure_pacing::command_generation;
use rules::{
    ClaimedInterrupt, CurrentProgress, DeliveryStage, ModeScope, OutputEvent, PresentedEvent,
    PriorUsage, ProofIdentity, RebuiltAgent, RetainedOperation, StoredRange, TurnTokens,
    UsageCounters, UsageReport, Withdrawal, WithdrawalState,
};

#[cfg(test)]
mod claimed_interrupt_progress_tests;
#[cfg(test)]
mod fixtures;
pub mod rules;
#[cfg(test)]
mod tests;

const FIELD: &str = "agent_cancel_output_revisions_v1";

// Older AMs commit a definitive refusal by incrementing the ordinary admission
// fence. A wider proof must stop at that write, even if the Agent revision did
// not change. Keep the historical text-only proof readable by those AMs.
const PRESENTATION: &str = "agent_control_presentation_v1";
const PRESENTATION_FENCE: &str = "agent_control_presentation_v1.admission_fence";

/// The earliest revision bridged by consecutive pure text commits for this
/// active Runtime turn. A regular Agent write makes the previous proof stale.
// formal: core — Read the first revision that added text bridges for this turn. | BSON | Take the current proof and its unsigned numbers. | cancel_output_revisions::rules::text_floor
pub fn floor(row: &Document, agent: &Agent, turn: u64) -> Option<u64> {
    let proof = runtime_observation(row, agent, FIELD)?;
    rules::text_floor(
        agent.conversation.active_turn,
        turn,
        stored_range(proof),
        agent.revision,
    )
}

/// Write the proof in the transaction publishing the exact durable delta batch.
// formal: core — Store what this batch proves about earlier revisions. | typed Agent equality and BSON | Rebuild the Agent that output alone would leave, then store the presented and the text range. | cancel_output_revisions::rules::consecutive_batch
pub fn record(
    row: &Document,
    before: &Agent,
    after: &Agent,
    logs: &[AgentLogKind],
    fields: &mut Document,
) {
    if !rules::consecutive_batch(
        logs.len(),
        before.revision,
        after.revision,
        before.conversation.last_seq,
        after.conversation.last_seq,
    ) {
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
            if !confirm_execution(&mut normalized, before, after, *operation_sequence) {
                return;
            }
            output
        }
        _ => logs,
    };
    // A usage observation changes an accounting checkpoint, not what an
    // Interrupt targets. Only accept the exact delta published by its fold.
    let derived;
    let usage = if let [event @ AgentLogKind::UsageUpdated { .. }] = logs {
        normalized
            .conversation
            .observations
            .usage
            .clone_from(&after.conversation.observations.usage);
        derived = usage_progress(before, after);
        Some(UsageReport {
            derived: derived.as_ref(),
            reported: event,
        })
    } else {
        None
    };
    let same_state = rules::output_only(
        &RebuiltAgent {
            rebuilt: &normalized,
            published: after,
        },
        usage,
        |rebuilt, published| rebuilt == published,
        |derived, reported| derived == reported,
    );
    let digests: Vec<Option<String>> = logs
        .iter()
        .map(|event| match event {
            AgentLogKind::ModeChanged { mode } => {
                Some(format!("{:x}", Sha256::digest(mode.as_bytes())))
            }
            _ => None,
        })
        .collect();
    let events = presented_events(logs, &digests);
    let output = &events[logs.len() - output.len()..];
    record_presentation(row, before, after, output, fields, same_state);
    if !rules::text_only(same_state, &events) {
        return;
    }
    let turn = before.conversation.active_turn;
    let Some(range) = rules::text_range(
        turn.and_then(|turn| floor(row, before, turn)),
        before.revision,
        after.revision,
        turn,
        before.conversation.runtime_generation,
    ) else {
        return;
    };
    fields.insert(
        FIELD,
        doc! {
            "from": range.from,
            "through": range.through,
            "turn": range.turn,
            "generation": range.generation,
            "agent_created_at": &before.created_at,
        },
    );
}

impl From<&AgentOperationRecord> for RetainedOperation {
    // formal: blocked — Copy the numbers of an operation and name its kind and delivery state. | Layer 2 operation record | The verifier does not see the kind or the state; the test names every one. | cancel_output_revisions::every_kind_and_state_of_an_operation_keeps_its_meaning
    fn from(operation: &AgentOperationRecord) -> Self {
        Self {
            sequence: operation.sequence,
            turn: operation.turn_sequence,
            generation: operation.runtime_generation,
            message: operation.intent.kind() == AgentOperationKind::SendMessage,
            stage: match operation.state {
                AgentOperationDelivery::DispatchFenced => DeliveryStage::DispatchFenced,
                AgentOperationDelivery::WriteConfirmed => DeliveryStage::WriteConfirmed,
                AgentOperationDelivery::ExecutionObserved
                | AgentOperationDelivery::PreWriteFailed
                | AgentOperationDelivery::RecoveryRequired
                | AgentOperationDelivery::RuntimeLost => DeliveryStage::Other,
            },
        }
    }
}

// formal: core — Repeat the execution confirmation that the first output of a turn publishes. | layer2_core::sandbox::AgentOperationRecord | Read the retained operation and the published observation time. | cancel_output_revisions::rules::confirms_execution
fn confirm_execution(
    normalized: &mut Agent,
    before: &Agent,
    after: &Agent,
    operation_sequence: u64,
) -> bool {
    let Some(operation) = normalized.conversation.operation.as_mut() else {
        return false;
    };
    let Some(at) = after
        .conversation
        .operation
        .as_ref()
        .and_then(|next| next.execution_observed_at.as_ref())
    else {
        return false;
    };
    if !rules::confirms_execution(
        RetainedOperation::from(&*operation),
        operation_sequence,
        before.conversation.active_turn,
        before.conversation.runtime_generation,
    ) {
        return false;
    }
    operation.mark_execution_observed(at.clone()).is_ok()
}

// formal: core — Build the one usage event that this change of the counters publishes. | layer2_core::sandbox::AgentUsageCheckpoint | Project both checkpoints and the active turn. | cancel_output_revisions::rules::usage_advances
fn usage_progress<'a>(before: &'a Agent, after: &'a Agent) -> Option<AgentLogKind> {
    let usage = after.conversation.observations.usage.as_ref()?;
    let turn = usage.current_turn?;
    // Both checkpoints are read the same way.
    let counted = |stored: &'a AgentUsageCheckpoint| {
        let turn = stored.current_turn.map(|turn| TurnTokens {
            sequence: turn.turn_sequence,
            input: turn.input_tokens,
            output: turn.output_tokens,
        });
        PriorUsage {
            counters: UsageCounters {
                input: stored.input_tokens,
                output: stored.output_tokens,
                turn,
            },
            stored,
        }
    };
    let previous = before.conversation.observations.usage.as_ref();
    if !rules::usage_advances(
        &counted(usage),
        &usage.conversation_id,
        previous.map(counted),
        after.conversation.active_turn,
        after.conversation.conversation_id.as_deref(),
        |old, new| old == new,
    ) {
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

/// A successful withdrawal is a user intent boundary. Give controls read
/// afterwards a distinct version, without inserting a conversation event.
// formal: core — Write the fences of a withdrawal and, for a first one in a turn, its new range. | BSON | Read the counter, the active turn and the presented range. | cancel_output_revisions::rules::withdrawal
pub fn withdrawal_update(row: &Document, agent: &Agent, replay: bool) -> Option<Document> {
    let mut increments = doc! { "agent_command_admission_fence": 1_i64 };
    let turn = agent.conversation.active_turn;
    let anchor = match rules::withdrawal(WithdrawalState {
        replay,
        floor: turn.and_then(|turn| presentation_floor(row, agent, turn)),
        turn,
        revision: agent.revision,
        fence: command_generation(row),
        generation: agent.conversation.runtime_generation,
    }) {
        Withdrawal::Refused => return None,
        Withdrawal::Fence => return Some(doc! { "$inc": increments }),
        Withdrawal::FenceAndPresentation => {
            increments.insert(PRESENTATION_FENCE, 1_i64);
            return Some(doc! { "$inc": increments });
        }
        Withdrawal::Restart(anchor) => anchor,
    };
    let revision = anchor.revision;
    let mut range = doc! {
        "from": revision, "through": revision, "turn": anchor.turn, "generation": anchor.generation,
        "agent_created_at": &agent.created_at, "admission_fence": anchor.fence,
    };
    if let Some(mode) = runtime_observation(row, agent, PRESENTATION)
        .and_then(|proof| proof.get_str("mode_digest").ok())
    {
        range.insert("mode_digest", mode);
    }
    Some(doc! { "$inc": increments, "$set": {
        "revision": revision, "record.revision": revision, PRESENTATION: range,
    }})
}

// formal: core — Read one stored count. | BSON | Take the field only as a 64-bit integer. | cancel_output_revisions::rules::stored_count
fn number(proof: &Document, key: &str) -> Option<u64> {
    rules::stored_count(proof.get_i64(key).ok())
}

// formal: core — Read the first revision and the turn of one proof. | BSON | Take both counts. | cancel_output_revisions::rules::stored_count
fn stored_range(proof: &Document) -> StoredRange {
    StoredRange {
        from: number(proof, "from"),
        turn: number(proof, "turn"),
    }
}

// formal: core — Borrow a stored proof only while it describes this exact Agent row. | BSON | Read its creation time, generation and last revision. | cancel_output_revisions::rules::proof_is_current
fn runtime_observation<'a>(row: &'a Document, agent: &Agent, field: &str) -> Option<&'a Document> {
    let proof = row.get_document(field).ok()?;
    rules::proof_is_current(
        ProofIdentity {
            created_at: proof.get_str("agent_created_at").ok(),
            generation: number(proof, "generation"),
            through: number(proof, "through"),
        },
        &agent.created_at,
        agent.conversation.runtime_generation,
        agent.revision,
    )
    .then_some(proof)
}

/// Includes a single-revision anchor. Only earlier revisions in the returned
/// interval can bridge output. An exact, provisional inspection preserves the
/// anchor so output between inspection and reserve can still be proved.
// formal: core — Read the first revision that presented progress bridges for this turn. | BSON | Take the current proof, its fence and the stored command counter. | cancel_output_revisions::rules::progress_floor
pub fn presentation_floor(row: &Document, agent: &Agent, turn: u64) -> Option<u64> {
    let proof = runtime_observation(row, agent, PRESENTATION)?;
    rules::progress_floor(
        agent.conversation.active_turn,
        turn,
        stored_range(proof),
        agent.revision,
        number(proof, "admission_fence"),
        command_generation(row),
    )
}

impl<'a> From<(&AgentLogKind, Option<&'a str>)> for OutputEvent<'a> {
    // formal: blocked — Give each log entry that can move or end a presented range its own name; every other entry is unlisted. | Layer 2 log entry | The verifier does not see the entry; the test names all of them, with the mode digest or the length of the text. | cancel_output_revisions::each_log_entry_has_its_own_output_event
    fn from((event, digest): (&AgentLogKind, Option<&'a str>)) -> Self {
        use AgentLogKind::*;
        match (event, digest) {
            (ModeChanged { .. }, Some(mode)) => Self::ModeChanged(mode),
            (UsageUpdated { .. }, _) => Self::UsageUpdated,
            (AgentMessageDelta { content, .. }, _) => Self::AgentMessageDelta(content.len()),
            (ToolCallStarted { .. }, _) => Self::ToolCallStarted,
            (ToolCallUpdated { .. }, _) => Self::ToolCallUpdated,
            (ToolOutputReported { .. }, _) => Self::ToolOutputReported,
            (ToolExitCodeReported { .. }, _) => Self::ToolExitCodeReported,
            (AgentMessage { .. }, _) => Self::AgentMessage,
            (TurnStarted { .. }, _) => Self::TurnStarted,
            (OwnerMessage { .. }, _) => Self::OwnerMessage,
            (TurnCompleted { .. }, _) => Self::TurnCompleted,
            (TurnInterrupted { .. }, _) => Self::TurnInterrupted,
            (StatusChanged { .. }, _) => Self::StatusChanged,
            (OperationDeliveryChanged { .. }, _) => Self::OperationDeliveryChanged,
            (FirstMessageChanged { .. }, _) => Self::FirstMessageChanged,
            (Usage { .. }, _) => Self::Usage,
            _ => Self::Unlisted,
        }
    }
}

// formal: core — Name each published event by its effect on the presented range. | layer2_core::sandbox::AgentLogKind | Take the event under its own name, with the mode digest or the length of its text. | cancel_output_revisions::rules::presented_event
fn presented_events<'a>(
    logs: &[AgentLogKind],
    digests: &'a [Option<String>],
) -> Vec<PresentedEvent<'a>> {
    let mut events = Vec::with_capacity(logs.len());
    for (event, digest) in logs.iter().zip(digests) {
        events.push(rules::presented_event((event, digest.as_deref()).into()));
    }
    events
}

// formal: core — Store the presented range that this batch leaves. | BSON | Carry the known mode of the same runtime, then encode the range at its original fields. | cancel_output_revisions::rules::presented_anchor
fn record_presentation(
    row: &Document,
    before: &Agent,
    after: &Agent,
    output: &[PresentedEvent<'_>],
    fields: &mut Document,
    same_state: bool,
) {
    // A runtime mode can be reported before TurnStarted. Carry only its
    // observation across ordinary turn boundaries, never the admission range.
    let known = rules::prior_mode(
        runtime_observation(row, before, PRESENTATION)
            .and_then(|proof| proof.get_str("mode_digest").ok()),
        &ModeScope {
            generation: before.conversation.runtime_generation,
            conversation: before.conversation.conversation_id.as_deref(),
            settings: &before.conversation.settings,
        },
        &ModeScope {
            generation: after.conversation.runtime_generation,
            conversation: after.conversation.conversation_id.as_deref(),
            settings: &after.conversation.settings,
        },
        |before, after| before == after,
    );
    let run = rules::presented_run(known, same_state, output);
    let turn = after.conversation.active_turn;
    let Some(anchor) = rules::presented_anchor(
        run,
        turn,
        turn.and_then(|turn| presentation_floor(row, before, turn)),
        after.revision,
        after.conversation.runtime_generation,
        command_generation(row),
    ) else {
        return;
    };
    let mut proof = doc! {
        "from": anchor.from as i64, "through": after.revision as i64,
        "turn": turn.map(|value| value as i64), "generation": anchor.generation as i64,
        "agent_created_at": &after.created_at, "admission_fence": anchor.fence as i64,
    };
    if let Some(mode) = run.mode {
        proof.insert("mode_digest", mode);
    }
    fields.insert(PRESENTATION, proof);
}

/// Place a claimed Interrupt immediately after the same-Turn progress proved on
/// this transaction's Agent row. Ordinary publication still validates and
/// fences the resulting mutation and binds the command before commit.
// formal: core — Move a claimed Interrupt behind proved progress of its own turn. | typed Agent equality | Read both ranges, then require that the Interrupt changes nothing else. | cancel_output_revisions::rules::interrupt_position
pub fn sequence_interrupt(
    row: &Document,
    current: &Agent,
    original: &AgentConversationMutation,
) -> Option<Box<AgentConversationMutation>> {
    let reported = match original.agent_logs.as_slice() {
        [AgentLogKind::OperationDeliveryChanged {
            operation_sequence,
            operation: AgentOperationKind::Interrupt,
            state: AgentOperationDelivery::DispatchFenced,
        }] => Some(*operation_sequence),
        _ => None,
    };
    let operation = original.agent.conversation.operation.as_ref()?;
    let presented = presentation_floor(row, current, operation.turn_sequence);
    let position = rules::interrupt_position(
        ClaimedInterrupt {
            claimed: original.command_claim.is_some(),
            guarded: original.admission_guard.is_some(),
            expected_revision: original.expected_agent_revision,
            expected_last_seq: original.expected_last_seq,
            revision: original.agent.revision,
            last_seq: original.agent.conversation.last_seq,
            reported,
            interrupts: operation.intent == AgentOperationIntent::Interrupt,
            sequence: operation.sequence,
        },
        CurrentProgress {
            status: current.status,
            revision: current.revision,
            last_seq: current.conversation.last_seq,
            text_floor: floor(row, current, operation.turn_sequence),
            progress_floor: presented,
        },
    )?;
    // Preserve every field other than those the original interrupt changes.
    let mut next = current.clone();
    next.revision = original.agent.revision;
    next.updated_at.clone_from(&original.agent.updated_at);
    next.conversation.last_seq = operation.sequence;
    next.conversation.operation = Some(operation.clone());
    let mut mutation = Box::new(original.clone());
    if rules::takes_usage(
        usage_progress(&original.agent, current).is_some(),
        presented,
        original.expected_agent_revision,
    ) {
        mutation
            .agent
            .conversation
            .observations
            .usage
            .clone_from(&current.conversation.observations.usage);
    }
    let moved = RebuiltAgent {
        rebuilt: &next,
        published: &mutation.agent,
    };
    if !rules::interrupt_alone(&moved, |next, prepared| next == prepared) {
        return None;
    }
    mutation.expected_agent_revision = current.revision;
    mutation.expected_last_seq = current.conversation.last_seq;
    mutation.agent.revision = position.revision;
    mutation.agent.conversation.last_seq = position.sequence;
    mutation.agent.conversation.operation.as_mut()?.sequence = position.sequence;
    mutation.agent_logs[0] = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: position.sequence,
        operation: AgentOperationKind::Interrupt,
        state: AgentOperationDelivery::DispatchFenced,
    };
    Some(mutation)
}
