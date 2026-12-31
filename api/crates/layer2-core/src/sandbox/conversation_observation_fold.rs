use cma_conversation_domain::agent_usage::{
    usage_advanced, TurnUsage, UsageProgress, UsageSnapshot,
};

use super::conversation_fold::{changed, FoldedConversationUpdate};
use super::{
    Agent, AgentConversationError, AgentLogKind, AgentMessageAssembly, AgentTurnUsage,
    AgentUsageCheckpoint,
};

pub(super) fn metadata(
    current: &Agent,
    assembly: &AgentMessageAssembly,
    observation: &layer3_adapter::ConversationMetadata,
    at: &str,
) -> Result<FoldedConversationUpdate, AgentConversationError> {
    let mut agent = current.clone();
    let metadata = &mut agent.conversation.observations.metadata;
    if let Some(path) = observation
        .working_directory
        .as_ref()
        .filter(|p| p.starts_with('/') && p.len() <= 4096 && !p.chars().any(char::is_control))
    {
        metadata.working_directory = Some(path.clone());
    }
    if let Some(description) = observation
        .description
        .as_ref()
        .filter(|d| !d.trim().is_empty() && d.len() <= 4096 && !d.chars().any(char::is_control))
    {
        let has_task_title = metadata.description_source
            == Some(super::AgentDescriptionSource::ProviderTitle)
            || (metadata.description_source == Some(super::AgentDescriptionSource::PromptPreview)
                && !metadata.description_is_setup_preview);
        if !has_task_title
            || observation.description_source == Some(super::AgentDescriptionSource::ProviderTitle)
        {
            let retained_setup = observation.description_input.is_none()
                && metadata.description.as_ref() == Some(description)
                && metadata.description_is_setup_preview;
            metadata.description_is_setup_preview = observation.description_source
                == Some(super::AgentDescriptionSource::PromptPreview)
                && (retained_setup
                    || current
                        .conversation
                        .first_message
                        .as_ref()
                        .is_some_and(|message| {
                            message.purpose == Some(super::FirstMessagePurpose::Setup)
                                && message.turn_sequence.is_some()
                                && match observation.description_input.as_ref() {
                                    Some(
                                        layer3_adapter::ConversationDescriptionInput::Current(text),
                                    ) => {
                                        message.turn_sequence == current.conversation.active_turn
                                            && text == &message.text
                                    }
                                    Some(layer3_adapter::ConversationDescriptionInput::First(
                                        text,
                                    )) => text == &message.text,
                                    None => false,
                                }
                        }));
            metadata.description = Some(description.clone());
            metadata.description_source = observation.description_source;
        }
    }
    if *metadata == current.conversation.observations.metadata {
        return Ok(FoldedConversationUpdate::Quiet(assembly.clone()));
    }
    let metadata = metadata.clone();
    changed(
        agent,
        vec![AgentLogKind::RuntimeMetadataChanged { metadata }],
        assembly.clone(),
        None,
        current.conversation.active_turn,
        false,
        at,
    )
}

pub(super) fn usage(
    current: &Agent,
    assembly: &AgentMessageAssembly,
    observation: &layer3_adapter::ConversationUsage,
    at: &str,
) -> Result<FoldedConversationUpdate, AgentConversationError> {
    let Some(conversation_id) = current.conversation.conversation_id.as_ref() else {
        return Ok(FoldedConversationUpdate::Quiet(assembly.clone()));
    };
    if observation.turn_id.is_empty()
        || observation.turn_id.len() > 256
        || observation.turn_id.chars().any(char::is_control)
    {
        return Ok(FoldedConversationUpdate::Quiet(assembly.clone()));
    }
    let previous = current.conversation.observations.usage.as_ref();
    // Context usage may fall at compaction; lifetime usage never does. A resume snapshot
    // for the previous source turn updates the lifetime baseline only, and a falling one
    // without an explicit reset is ambiguous, so replay never turns into consumption.
    let Some(advanced) = usage_advanced(
        previous.map(usage_progress),
        previous.is_some_and(|usage| usage.conversation_id == *conversation_id),
        previous.is_some_and(|usage| usage.source_turn == observation.turn_id),
        current.conversation.active_turn,
        UsageSnapshot {
            input_tokens: observation.input_tokens,
            output_tokens: observation.output_tokens,
            last_input_tokens: observation.last_input_tokens,
            last_output_tokens: observation.last_output_tokens,
            counters_reset: observation.counters_reset,
        },
    ) else {
        return Ok(FoldedConversationUpdate::Quiet(assembly.clone()));
    };
    let next = AgentUsageCheckpoint {
        conversation_id: conversation_id.clone(),
        source_turn: observation.turn_id.clone(),
        source_input: advanced.source_input,
        source_output: advanced.source_output,
        input_tokens: advanced.input_tokens,
        output_tokens: advanced.output_tokens,
        context_used: observation.context_used,
        context_window: observation.context_window,
        current_turn: advanced.turn.map(|turn| AgentTurnUsage {
            turn_sequence: turn.turn_sequence,
            input_tokens: turn.input_tokens,
            output_tokens: turn.output_tokens,
        }),
    };
    if previous == Some(&next) {
        return Ok(FoldedConversationUpdate::Quiet(assembly.clone()));
    }
    let log = usage_log(&next);
    let mut agent = current.clone();
    agent.conversation.observations.usage = Some(next);
    changed(
        agent,
        vec![log],
        assembly.clone(),
        None,
        current.conversation.active_turn,
        false,
        at,
    )
}

fn usage_progress(usage: &AgentUsageCheckpoint) -> UsageProgress {
    UsageProgress {
        source_input: usage.source_input,
        source_output: usage.source_output,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        turn: usage.current_turn.map(|turn| TurnUsage {
            turn_sequence: turn.turn_sequence,
            input_tokens: turn.input_tokens,
            output_tokens: turn.output_tokens,
        }),
    }
}

fn usage_log(usage: &AgentUsageCheckpoint) -> AgentLogKind {
    AgentLogKind::UsageUpdated {
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        context_used: usage.context_used,
        context_window: usage.context_window,
        turn_sequence: usage.current_turn.map(|t| t.turn_sequence),
        turn_input_tokens: usage.current_turn.map_or(0, |t| t.input_tokens),
        turn_output_tokens: usage.current_turn.map_or(0, |t| t.output_tokens),
    }
}
