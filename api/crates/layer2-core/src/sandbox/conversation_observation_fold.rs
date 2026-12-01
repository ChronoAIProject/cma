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
    let mut next = previous.cloned().unwrap_or_default();
    let same = previous.is_some_and(|p| p.conversation_id == *conversation_id);
    // Explicit consumed-counter resets carry no consumed tokens themselves.
    // Context usage may fall at compaction; lifetime usage never does.
    let reset = observation.counters_reset
        && observation.input_tokens == 0
        && observation.output_tokens == 0;
    let delta = if reset {
        (0, 0)
    } else if same {
        if observation.input_tokens < next.source_input
            || observation.output_tokens < next.source_output
        {
            // A regressing snapshot without an explicit reset is ambiguous. Do
            // not turn replay, estimates, or missing evidence into consumption.
            return Ok(FoldedConversationUpdate::Quiet(assembly.clone()));
        }
        (
            observation.input_tokens - next.source_input,
            observation.output_tokens - next.source_output,
        )
    } else {
        (observation.input_tokens, observation.output_tokens)
    };
    let mut source_cache = observation
        .cached_input_tokens
        .filter(|cached| *cached <= observation.input_tokens);
    let cache_delta = if reset {
        source_cache = None;
        None
    } else if same {
        let baseline = known_cache(next.source_input, next.source_cached_input_tokens);
        let difference = source_cache
            .zip(baseline)
            .and_then(|(current, previous)| current.checked_sub(previous))
            .filter(|cached| *cached <= delta.0);
        if delta.0 == 0 {
            source_cache = next.source_cached_input_tokens.or(source_cache);
        } else if baseline.is_some() && difference.is_none() {
            source_cache = None;
        }
        difference
    } else {
        source_cache
    };
    // An absolute snapshot covers an older reader's missing split when this
    // period accounts for all lifetime input.
    next.cached_input_tokens = if same && !reset && next.input_tokens == next.source_input {
        source_cache.or(if delta.0 == 0 {
            next.cached_input_tokens
        } else {
            None
        })
    } else {
        accumulate_cache(
            next.input_tokens,
            next.cached_input_tokens,
            delta.0,
            cache_delta,
        )
    };
    next.input_tokens = next.input_tokens.saturating_add(delta.0);
    next.output_tokens = next.output_tokens.saturating_add(delta.1);
    if let Some(turn_sequence) = current.conversation.active_turn {
        let newly_seen_turn = next
            .current_turn
            .as_ref()
            .is_none_or(|t| t.turn_sequence != turn_sequence);
        // Replayed snapshots from the previous source turn may arrive more
        // than once before the new turn emits its first snapshot.
        if !newly_seen_turn || previous.is_none() || next.source_turn != observation.turn_id {
            let turn = next
                .current_turn
                .filter(|turn| turn.turn_sequence == turn_sequence)
                .unwrap_or(AgentTurnUsage {
                    turn_sequence,
                    input_tokens: 0,
                    cached_input_tokens: None,
                    output_tokens: 0,
                });
            let (turn_delta, turn_cache) = if reset {
                ((0, 0), None)
            } else if previous.is_none() {
                (
                    (
                        observation.last_input_tokens,
                        observation.last_output_tokens,
                    ),
                    observation
                        .last_cached_input_tokens
                        .filter(|cached| *cached <= observation.last_input_tokens),
                )
            } else {
                (delta, cache_delta)
            };
            next.current_turn = Some(AgentTurnUsage {
                input_tokens: turn.input_tokens.saturating_add(turn_delta.0),
                cached_input_tokens: accumulate_cache(
                    turn.input_tokens,
                    turn.cached_input_tokens,
                    turn_delta.0,
                    turn_cache,
                ),
                output_tokens: turn.output_tokens.saturating_add(turn_delta.1),
                ..turn
            });
        }
    }
    next.conversation_id = conversation_id.clone();
    next.source_turn = observation.turn_id.clone();
    next.source_input = observation.input_tokens;
    next.source_cached_input_tokens = source_cache;
    next.source_output = observation.output_tokens;
    next.context_used = observation.context_used;
    next.context_window = observation.context_window;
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

fn known_cache(input: u64, cached: Option<u64>) -> Option<u64> {
    cached.or_else(|| (input == 0).then_some(0))
}

fn accumulate_cache(
    previous_input: u64,
    previous_cache: Option<u64>,
    input_delta: u64,
    cache_delta: Option<u64>,
) -> Option<u64> {
    match cache_delta {
        Some(cached) => known_cache(previous_input, previous_cache)?.checked_add(cached),
        None if input_delta == 0 => previous_cache,
        None => None,
    }
}

fn usage_log(usage: &AgentUsageCheckpoint) -> AgentLogKind {
    AgentLogKind::UsageUpdated {
        input_tokens: usage.input_tokens,
        cached_input_tokens: usage.cached_input_tokens,
        output_tokens: usage.output_tokens,
        context_used: usage.context_used,
        context_window: usage.context_window,
        turn_sequence: usage.current_turn.map(|t| t.turn_sequence),
        turn_input_tokens: usage.current_turn.map_or(0, |t| t.input_tokens),
        turn_cached_input_tokens: usage.current_turn.and_then(|t| t.cached_input_tokens),
        turn_output_tokens: usage.current_turn.map_or(0, |t| t.output_tokens),
    }
}
