//! Prompt eligibility and preparation pacing for a retained command.

use cma_conversation_types::sandbox::agent_io::{AgentActor, AgentCommand, AgentInputOrder, AgentSourceKind};

use super::turn_rules::{
    turn_ownership, turn_preparation, OwnershipCheck, OwnershipStep, PreparationCheck, PreparationStep,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_worker_rules_spec.rs");

// Rule — Check a Message's actual owner heartbeat before computing its remaining cooldown.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prompt_answers(owner, command, can_start, cooldown),
    ensures turn_prompt_cooldown_rule(owner, command, can_start, cooldown, result)
))]
pub fn turn_prompt_cooldown<'a, C, M, O, D>(
    owner: Option<&'a O>,
    command: &AgentCommand<C, M>,
    can_start: impl FnOnce(&'a O) -> bool,
    cooldown: impl FnOnce() -> D,
) -> Option<D> {
    let message = matches!(command, AgentCommand::Message { .. });
    let check = OwnershipCheck::Prompt { owned: owner.is_some(), message, can_start: None };
    if !matches!(turn_ownership(check), OwnershipStep::CheckPrompt) {
        return None;
    }
    let Some(owner) = owner else {
        return None;
    };
    let check = OwnershipCheck::Prompt { owned: true, message, can_start: Some(can_start(owner)) };
    if matches!(turn_ownership(check), OwnershipStep::Cooldown) {
        Some(cooldown())
    } else {
        None
    }
}

// Rule — Give only a Message ordered InterruptAfterTurn priority zero, preserving its admission order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_queue_priority_rule(command, admission, result)
))]
pub fn turn_queue_priority<C, M>(command: &AgentCommand<C, M>, admission: u64) -> (u8, u64) {
    let priority = if matches!(
        command,
        AgentCommand::Message { order: AgentInputOrder::InterruptAfterTurn { .. }, .. }
    ) {
        0
    } else {
        1
    };
    (priority, admission)
}

// Rule — Return the exact fast delay for a channel or priority-zero command before evaluating its ordinary age.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prepare_delay_answers(command, actor, source, fallback),
    ensures turn_prepare_delay_rule(command, actor, source, fast, fallback, result)
))]
pub fn turn_prepare_delay<C, M, D>(
    command: &AgentCommand<C, M>,
    actor: &AgentActor,
    source: AgentSourceKind,
    admission: u64,
    fast: D,
    fallback: impl FnOnce() -> D,
) -> D {
    let check = PreparationCheck::Delay {
        channel_actor: matches!(actor, AgentActor::Channel { .. }),
        channel_source: matches!(source, AgentSourceKind::Channel),
        priority: turn_queue_priority(command, admission).0,
    };
    if matches!(turn_preparation::<()>(check), PreparationStep::Fast) {
        fast
    } else {
        fallback()
    }
}
