//! Decide what the Sandbox update view reports from one set of service observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_update_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateState {
    UpToDate,
    Available,
    Queued,
    Updating,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RuntimeUpdateFacts<'a> {
    pub followup: bool,
    pub reviving: bool,
    pub pending: bool,
    pub started: bool,
    pub failed: bool,
    pub same_home: bool,
    pub qualified: bool,
    pub confirmed: bool,
    pub current_version: Option<&'a str>,
    pub latest_version: &'a str,
    pub service_allows_update: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct UpdateDecision {
    pub state: UpdateState,
    pub can_update: bool,
    pub update_available: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_update_rule(facts, result)))]
pub fn runtime_update_decision(facts: RuntimeUpdateFacts<'_>) -> UpdateDecision {
    let available = facts.same_home
        && facts.qualified
        && facts.confirmed
        && match facts.current_version {
            Some(current) => current != facts.latest_version,
            None => false,
        };
    let state = if facts.followup {
        UpdateState::Queued
    } else if facts.pending {
        if facts.failed {
            UpdateState::Failed
        } else if facts.reviving || !facts.started {
            UpdateState::Queued
        } else {
            UpdateState::Updating
        }
    } else if available {
        UpdateState::Available
    } else {
        UpdateState::UpToDate
    };
    UpdateDecision {
        state,
        can_update: !facts.followup && facts.service_allows_update,
        update_available: available,
    }
}
