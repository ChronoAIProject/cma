//! Validation of retained binding lifecycle evidence.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BINDING_CONFORMANCE_LEVEL: u8 = 2;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum State {
    Provisioning,
    Ready,
    Failed,
    Retired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Work {
    Idle,
    RetireCurrentConversations,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Lifecycle<'a> {
    pub generation: u64,
    pub revision: u64,
    pub level: u8,
    pub previous: Option<u64>,
    pub borrowed_agent: Option<(&'a str, &'a str)>,
    pub state: State,
    pub work: Work,
    pub has_environment: bool,
    pub timestamps: Option<(u64, u64)>,
}

// Rule — A retained binding has ordered versions and times and a lifecycle compatible with its work and hierarchy ownership.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_lifecycle_rule(facts, result)))]
pub fn lifecycle_allowed(facts: Lifecycle<'_>) -> bool {
    if facts.generation == 0
        || facts.revision == 0
        || !(1..=BINDING_CONFORMANCE_LEVEL).contains(&facts.level)
    {
        return false;
    }
    if let Some((created, updated)) = facts.timestamps {
        if updated < created {
            return false;
        }
    } else {
        return false;
    }
    if let Some(previous) = facts.previous {
        if previous >= facts.generation {
            return false;
        }
    }
    if let Some((agent, worktree)) = facts.borrowed_agent {
        if agent.is_empty()
            || worktree.is_empty()
            || facts.previous.is_some()
            || !matches!(facts.state, State::Ready | State::Retired)
            || !matches!(facts.work, Work::Idle | Work::RetireCurrentConversations)
            || facts.level != 1
        {
            return false;
        }
    }
    match facts.state {
        State::Ready => matches!(facts.work, Work::Idle) && facts.previous.is_none(),
        State::Provisioning => !matches!(facts.work, Work::Idle) && facts.has_environment,
        State::Failed | State::Retired => true,
    }
}
