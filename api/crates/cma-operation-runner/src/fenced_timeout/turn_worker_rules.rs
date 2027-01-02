//! Prompt eligibility and preparation pacing for a retained command.

use super::turn_rules::{turn_ownership, turn_preparation, OwnershipCheck, OwnershipStep, PreparationCheck, PreparationStep};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_worker_rules_spec.rs");

// Rule — Check a Message's actual owner heartbeat before computing its remaining cooldown.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prompt_answers(owner, message, can_start, cooldown),
    ensures turn_prompt_cooldown_rule(owner, message, can_start, cooldown, result)
))]
pub fn turn_prompt_cooldown<'a, O, D>(
    owner: Option<&'a O>,
    message: bool,
    can_start: impl FnOnce(&'a O) -> bool,
    cooldown: impl FnOnce() -> D,
) -> Option<D> {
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

// Rule — Return the exact fast delay for a channel or priority-zero command before evaluating its ordinary age.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prepare_delay_answers(channel_actor, channel_source, priority, fallback),
    ensures turn_prepare_delay_rule(channel_actor, channel_source, priority, fast, fallback, result)
))]
pub fn turn_prepare_delay<D>(
    channel_actor: bool,
    channel_source: bool,
    priority: u8,
    fast: D,
    fallback: impl FnOnce() -> D,
) -> D {
    let check = PreparationCheck::Delay {
        channel_actor,
        channel_source,
        priority,
    };
    if matches!(turn_preparation::<()>(check), PreparationStep::Fast) {
        fast
    } else {
        fallback()
    }
}
