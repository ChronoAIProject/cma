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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UpdateNotice<'a> {
    pub followup: bool,
    pub user_selected: bool,
    pub unknown_origin: bool,
    pub machine: bool,
    pub same_home: bool,
    pub can_update: bool,
    pub requires_grant: bool,
    pub pending: bool,
    pub failed: bool,
    pub reviving: bool,
    pub queued: bool,
    pub confirmed: bool,
    pub machine_blocked: bool,
    pub qualified: bool,
    pub status_reason: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures update_notice_rule(facts, result)))]
pub fn update_notice(facts: UpdateNotice<'_>) -> Option<&str> {
    if facts.followup {
        return Some("Resuming the retained runtime on its original image before updating.");
    }
    if facts.user_selected {
        return Some("Managed runtime updates require a managed Sandbox image.");
    }
    if facts.unknown_origin {
        return Some("The original source of this Sandbox image is unknown. Managed runtime updates require a confirmed origin. If you used the platform's default image, contact the deployment operator to check this Sandbox's image origin and update eligibility.");
    }
    if !facts.same_home && !facts.can_update {
        return Some(
            "Runtime updates require a retained managed home and its original runtime identity.",
        );
    }
    if facts.requires_grant {
        return Some(
            "Runtime updates for this retained startup policy require a deployment operator grant.",
        );
    }
    if facts.pending {
        if facts.failed {
            return None;
        }
        if facts.reviving {
            return Some("Resuming the retained runtime on its original image before updating.");
        }
        if facts.queued {
            return Some("Waiting for all active turns and queued messages to finish.");
        }
        return Some("Updating runtime software while keeping the same home and conversations.");
    }
    if !facts.confirmed {
        return Some("The current Desktop runtime could not be confirmed.");
    }
    if facts.machine_blocked {
        return Some("Managed Machine runtime updates are disabled for this Sandbox.");
    }
    if !facts.qualified {
        return if facts.machine {
            Some("A verified Machine runtime release is unavailable.")
        } else {
            Some("The latest Agent runtime has not been verified for Desktop.")
        };
    }
    if facts.can_update {
        None
    } else {
        facts.status_reason
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_guidance_rule(can_update, same_home, working, result)))]
pub fn retry_guidance(can_update: bool, same_home: bool, working: bool) -> &'static str {
    if can_update {
        "Retry the runtime update after reviewing the target image."
    } else if !same_home {
        "Retry requires a confirmed retained managed home. Contact the deployment operator for recovery help."
    } else if working {
        "Retry is currently unavailable. Check the Sandbox status again after the current work finishes."
    } else {
        "Retry is unavailable. Contact the deployment operator for help recovering your retained home."
    }
}
