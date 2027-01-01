//! Decide whether a retirement ends every open physical effect of an Agent by itself.
use super::AgentEffect;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_debt_rules_spec.rs");

// Rule — A worktree, a home and an open conversation end with the home and the runtime that a retirement removes. An open close or removal needs its own proof first.
#[cfg_attr(verus_keep_ghost, verus_spec(local => ensures retirement_effect_rule(effect, local)))]
pub fn effect_is_retirement_local(effect: AgentEffect) -> bool {
    match effect {
        AgentEffect::AddWorktree => true,
        AgentEffect::MaterializeHome => true,
        AgentEffect::OpenConversation => true,
        AgentEffect::CloseProcess => false,
        AgentEffect::RemoveHome => false,
        AgentEffect::RemoveWorktree => false,
    }
}

// Rule — One open effect that the retirement does not end is enough to hold it, at whatever place it is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(local => ensures retirement_effects_rule(effects, local)))]
pub fn every_effect_is_retirement_local(effects: &[AgentEffect]) -> bool {
    let mut local = true;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= effects.len(),
            local == forall |i: int| 0 <= i < index ==> ends_with_the_retirement(#[trigger] effects@[i]),
        decreases effects.len() - index,
    ))]
    while index < effects.len() {
        let ends = effect_is_retirement_local(effects[index]);
        local = local && ends;
        index += 1;
    }
    local
}
