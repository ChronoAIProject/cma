//! Whether an admission that lost a race may observe its Agent once more.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("refresh_rules_spec.rs");

use super::admission_rules::{Refresh, Work};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Order {
    Append,
    AfterTurn,
    AfterLatestTurn,
    InterruptAfterTurn,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentState {
    Ready,
    Working,
    WaitingApproval,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentState {
    Active,
    Other,
}

// Rule — An admission with a pinned Agent revision or through a binding keeps its first observation.
#[cfg_attr(verus_keep_ghost, verus_spec(pinned => ensures pinned_observation_rule(revision, binding, pinned)))]
pub fn pinned_observation(revision: Option<u64>, binding: Option<u64>) -> bool {
    revision.is_some() || binding.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Retained<'a> {
    /// The binding policy that the caller has pinned.
    pub pinned: Option<Option<u64>>,
    pub stop_requested: bool,
    pub conversation: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    /// The runtime of the Sandbox has named its boot.
    pub booted: bool,
    pub parent: ParentState,
    pub state: AgentState,
    pub active_turn: Option<u64>,
    pub may_interrupt: bool,
    pub may_steer: bool,
}

// Rule — A retained Agent is observed again only for a plain following message, or for a control of its running turn that its runtime supports.
#[cfg_attr(verus_keep_ghost, verus_spec(refresh => ensures retained_refresh_rule(agent, work, order, external_event, refresh)))]
pub fn retained_refresh(
    agent: Retained<'_>,
    work: Work,
    order: Option<Order>,
    external_event: bool,
) -> Refresh {
    let retained = agent.pinned.is_none()
        && !agent.stop_requested
        && agent.conversation.is_some()
        && agent.runtime_generation.is_some()
        && agent.booted
        && matches!(agent.parent, ParentState::Active);
    if !retained {
        return Refresh::Disabled;
    }
    let running = agent.active_turn.is_some();
    match work {
        Work::Message => {
            if matches!(order, Some(Order::Append | Order::AfterLatestTurn))
                && !external_event
                && !matches!(agent.state, AgentState::Other)
            {
                Refresh::Retained
            } else {
                Refresh::Disabled
            }
        }
        Work::Interrupt => {
            if running
                && agent.may_interrupt
                && matches!(
                    agent.state,
                    AgentState::Working | AgentState::WaitingApproval
                )
            {
                Refresh::RetainedControl
            } else {
                Refresh::Disabled
            }
        }
        Work::Steer => {
            if running && agent.may_steer && matches!(agent.state, AgentState::Working) {
                Refresh::RetainedControl
            } else {
                Refresh::Disabled
            }
        }
        Work::Answer(_) => {
            if running && matches!(agent.state, AgentState::WaitingApproval) {
                Refresh::RetainedControl
            } else {
                Refresh::Disabled
            }
        }
    }
}

// Rule — A following message is reserved behind the observed turn only when a turn runs.
#[cfg_attr(verus_keep_ghost, verus_spec(follows => ensures follows_turn_rule(refresh, active_turn, follows)))]
pub fn follows_turn(refresh: Refresh, active_turn: Option<u64>) -> bool {
    matches!(refresh, Refresh::Retained) && active_turn.is_some()
}

// Rule — A refreshed retained admission that now runs through a binding has another target.
#[cfg_attr(verus_keep_ghost, verus_spec(changed => ensures gained_binding_rule(refresh, binding, changed)))]
pub fn gained_binding(refresh: Refresh, binding: Option<u64>) -> bool {
    matches!(refresh, Refresh::Retained | Refresh::RetainedControl) && binding.is_some()
}

// Rule — A revision never goes back.
#[cfg_attr(verus_keep_ghost, verus_spec(back => ensures regressed_rule(previous, next, back)))]
pub fn regressed(previous: u64, next: u64) -> bool {
    next < previous
}
