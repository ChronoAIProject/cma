use super::task_status::delivery_stage;
use cma_conversation_domain::prompt_progress::{
    approval_position, output_observes_first_message, output_observes_operation,
    queued_dispatch_match, tool_text_is_cut, turn_settles_first_message, valid_failure_class,
    DispatchMatch, FirstMessageStage, OperationEvidence,
};
use cma_conversation_domain::semantic_output::bounded_prefix;
pub(super) use cma_conversation_domain::semantic_output::{append_bounded, bounded_ref};
use layer3_adapter::{ContentBlock, ConversationUpdate};

use super::{
    Agent, AgentConversationError, AgentLogKind, AgentMessageAssembly, AgentOperationIntent,
    FirstMessageDelivery, FirstMessageFailure,
};

pub(super) fn observe_operation(
    agent: &mut Agent,
    prompt_evidence: bool,
    interruption_evidence: bool,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
) -> Result<(), AgentConversationError> {
    let Some(record) = agent.conversation.operation.as_ref() else {
        return Ok(());
    };
    let needed = match &record.intent {
        AgentOperationIntent::Interrupt => OperationEvidence::Interruption,
        AgentOperationIntent::UpdateSettings { .. }
        | AgentOperationIntent::RefreshContext { .. } => OperationEvidence::Unseen,
        _ => OperationEvidence::Prompt,
    };
    let stage = delivery_stage(record.state);
    if !output_observes_operation(needed, prompt_evidence, interruption_evidence, stage) {
        return Ok(());
    }
    let queue_index = matching_queued_dispatch(agent)?;
    let record = agent
        .conversation
        .operation
        .as_mut()
        .expect("the observed operation was checked");
    record
        .mark_execution_observed(at.to_owned())
        .map_err(|_| AgentConversationError::InvalidState("operation evidence was refused"))?;
    logs.push(AgentLogKind::OperationDeliveryChanged {
        operation_sequence: record.sequence,
        operation: record.intent.kind(),
        state: record.state,
    });
    if let Some(index) = queue_index {
        agent.conversation.queued_messages[index]
            .mark_execution_observed()
            .map_err(|_| {
                AgentConversationError::InvalidState("queued-message evidence was refused")
            })?;
    }
    Ok(())
}

fn matching_queued_dispatch(agent: &Agent) -> Result<Option<usize>, AgentConversationError> {
    let Some(operation) = agent.conversation.operation.as_ref() else {
        return Ok(None);
    };
    let AgentOperationIntent::SendMessage { payload_sha256 } = &operation.intent else {
        return Ok(None);
    };
    let matches = agent
        .conversation
        .queued_messages
        .iter()
        .enumerate()
        .filter(|(_, message)| {
            matches!(
                message.state,
                super::QueuedMessageState::DispatchFenced
                    | super::QueuedMessageState::RecoveryRequired
            ) && message.payload_sha256 == *payload_sha256
                && message.dispatch_fenced_at.as_deref()
                    == Some(operation.dispatch_fenced_at.as_str())
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    match queued_dispatch_match(&matches) {
        DispatchMatch::None => Ok(None),
        DispatchMatch::One(index) => Ok(Some(index)),
        DispatchMatch::Ambiguous => Err(AgentConversationError::Corrupt(
            "multiple queue items match one operation fence".into(),
        )),
    }
}

const fn first_message_stage(state: FirstMessageDelivery) -> FirstMessageStage {
    match state {
        FirstMessageDelivery::Queued => FirstMessageStage::Queued,
        FirstMessageDelivery::DispatchFenced => FirstMessageStage::Fenced,
        FirstMessageDelivery::WriteConfirmed => FirstMessageStage::Written,
        FirstMessageDelivery::ExecutionObserved => FirstMessageStage::Observed,
        FirstMessageDelivery::Completed => FirstMessageStage::Completed,
        FirstMessageDelivery::Failed => FirstMessageStage::Failed,
        FirstMessageDelivery::RecoveryRequired => FirstMessageStage::Uncertain,
    }
}

pub(super) fn observe_first_message(
    agent: &mut Agent,
    prompt_evidence: bool,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
) -> Result<(), AgentConversationError> {
    let Some(record) = agent.conversation.first_message.as_mut() else {
        return Ok(());
    };
    if !output_observes_first_message(first_message_stage(record.state), prompt_evidence) {
        return Ok(());
    }
    record
        .mark_execution_observed(at.to_owned())
        .map_err(|_| AgentConversationError::InvalidState("first-message evidence was refused"))?;
    logs.push(AgentLogKind::FirstMessageChanged {
        state: record.state,
        recovery_generation: record.recovery_generation,
    });
    Ok(())
}

pub(super) fn complete_first_message(
    agent: &mut Agent,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
) -> Result<(), AgentConversationError> {
    let Some(record) = agent.conversation.first_message.as_mut() else {
        return Ok(());
    };
    if !turn_settles_first_message(first_message_stage(record.state)) {
        return Ok(());
    }
    record.complete(at.to_owned()).map_err(|_| {
        AgentConversationError::InvalidState("first-message completion was refused")
    })?;
    logs.push(AgentLogKind::FirstMessageChanged {
        state: record.state,
        recovery_generation: record.recovery_generation,
    });
    Ok(())
}

pub(super) fn fail_first_message(
    agent: &mut Agent,
    class: &str,
    detail: &str,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
) -> Result<(), AgentConversationError> {
    let Some(record) = agent.conversation.first_message.as_mut() else {
        return Ok(());
    };
    if !turn_settles_first_message(first_message_stage(record.state)) {
        return Ok(());
    }
    let class = if valid_failure_class(class) {
        class
    } else {
        "agent_turn_failed"
    };
    let failure = FirstMessageFailure::new(class, bounded(detail.to_owned(), 4 * 1024), false, at)
        .map_err(|_| AgentConversationError::InvalidState("first-message failure was invalid"))?;
    record
        .fail(failure)
        .map_err(|_| AgentConversationError::InvalidState("first-message failure was refused"))?;
    logs.push(AgentLogKind::FirstMessageChanged {
        state: record.state,
        recovery_generation: record.recovery_generation,
    });
    Ok(())
}

pub(super) fn flush_message(assembly: &AgentMessageAssembly) -> Vec<AgentLogKind> {
    (!assembly.content.is_empty())
        .then(|| AgentLogKind::AgentMessage {
            content: assembly.content.clone(),
        })
        .into_iter()
        .collect()
}

pub(super) fn active_turn(agent: &Agent) -> Result<u64, AgentConversationError> {
    agent
        .conversation
        .active_turn
        .ok_or(AgentConversationError::InvalidState("no turn is active"))
}

pub(super) fn prompt_evidence(update: &ConversationUpdate) -> (&ConversationUpdate, bool) {
    match update.effect() {
        ConversationUpdate::WithoutPromptEvidence(update) => {
            let (update, _) = prompt_evidence(update);
            (update, false)
        }
        update => {
            let is_evidence = update.turn_evidence().is_some();
            (update, is_evidence)
        }
    }
}

pub(super) fn approval_detail(options: &[layer3_adapter::PermissionOption]) -> Option<String> {
    let names = options
        .iter()
        .map(|option| option.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    (!names.is_empty()).then(|| bounded(names, 4 * 1024))
}

pub(super) fn plain_text(content: &ContentBlock) -> Option<&str> {
    match content {
        ContentBlock::Text(text) => Some(&text.text),
        _ => None,
    }
}

pub(super) fn validate_prompt_identity(
    current: &Agent,
    prompt_id: &layer3_adapter::PromptIdentity,
) -> Result<(), AgentConversationError> {
    let conversation = current.conversation.conversation_id.as_deref().ok_or(
        AgentConversationError::InvalidState("terminal prompt identity has no conversation"),
    )?;
    let generation =
        current
            .conversation
            .runtime_generation
            .ok_or(AgentConversationError::InvalidState(
                "terminal prompt identity has no generation",
            ))?;
    let turn = current
        .conversation
        .active_turn
        .ok_or(AgentConversationError::InvalidState(
            "terminal prompt identity has no active turn",
        ))?;
    if layer3_adapter::PromptIdentity::new(conversation, generation, turn) != *prompt_id {
        return Err(AgentConversationError::InvalidState(
            "terminal prompt identity does not match the active turn",
        ));
    }
    Ok(())
}

pub(super) fn wire_name<T: serde::Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => "unknown".into(),
    }
}

pub(super) fn bounded(mut value: String, limit: usize) -> String {
    let end = bounded_prefix(&value, limit).len();
    value.truncate(end);
    value
}

pub(super) fn recorded_tool_output(
    fields: &layer3_adapter::ToolCallUpdateFields,
) -> Option<super::RecordedToolOutput> {
    recorded_tool_blocks(layer3_adapter::reported_tool_text(fields))
}

pub(super) fn recorded_initial_tool_output(
    call: &layer3_adapter::ToolCall,
) -> Option<super::RecordedToolOutput> {
    recorded_tool_blocks(layer3_adapter::reported_tool_call_text(call))
}

fn recorded_tool_blocks<'a>(
    blocks: impl IntoIterator<Item = std::borrow::Cow<'a, str>>,
) -> Option<super::RecordedToolOutput> {
    let mut text = String::new();
    let mut reported = false;
    let mut truncated = false;
    for block in blocks {
        if reported {
            truncated |= tool_text_is_cut(text.len(), 1, 16 * 1024);
            append_bounded(&mut text, "\n", 16 * 1024);
        }
        reported = true;
        truncated |= tool_text_is_cut(text.len(), block.len(), 16 * 1024);
        append_bounded(&mut text, block.as_ref(), 16 * 1024);
    }
    reported.then_some(super::RecordedToolOutput { text, truncated })
}

pub(super) fn settle_turn_policy(
    agent: &mut Agent,
    logs: &mut Vec<AgentLogKind>,
) -> Result<(), AgentConversationError> {
    if let Some(timeout) = agent
        .conversation
        .turn_timeout
        .as_ref()
        .filter(|timeout| timeout.is_open())
    {
        let superseded = timeout.supersede(timeout.revision()).map_err(|_| {
            AgentConversationError::InvalidState("turn deadline settlement was refused")
        })?;
        let resolved = superseded
            .approval_events_since(timeout)
            .map_err(|_| AgentConversationError::InvalidState("approval resolution was refused"))?;
        let ends = logs
            .iter()
            .map(|kind| {
                matches!(
                    kind,
                    AgentLogKind::TurnCompleted { .. }
                        | AgentLogKind::TurnFailed { .. }
                        | AgentLogKind::TurnInterrupted { .. }
                )
            })
            .collect::<Vec<_>>();
        let position = approval_position(&ends);
        logs.splice(position..position, resolved);
        agent.conversation.turn_timeout = Some(superseded);
    }
    Ok(())
}
