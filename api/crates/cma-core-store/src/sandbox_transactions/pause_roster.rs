//! Retained Agent pages and profile roster checks for Pause.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_roster_spec.rs");

// Rule — Read another roster entry only when the count is below the existing capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures revive_agent_slot_rule(captured, capacity, available)))]
pub fn revive_agent_slot_available(captured: usize, capacity: u32) -> bool {
    captured < capacity as usize
}

/// Rule — A Workspace of the Pause roster belongs to the paused Sandbox and its owner.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures roster_workspace_rule(stored, sandbox_id, owner, accepted)))]
pub fn roster_workspace_matches(stored: (&str, &str), sandbox_id: &str, owner: &str) -> bool {
    stored.0 == sandbox_id && stored.1 == owner
}

/// Rule — A page is complete when the probe finds no further Agent. A further row needs a valid ID to count.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures retained_page_rule(further, complete)))]
pub fn retained_page_complete<I, E>(further: Option<Result<I, E>>) -> Result<bool, E> {
    match further {
        None => Ok(true),
        Some(Ok(_)) => Ok(false),
        Some(Err(error)) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RosterStep {
    Complete,
    ReadNext,
    Conflict,
}

/// Rule — A roster ends when no profile waits. A short page that leaves one waiting is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures roster_step_rule(pending, rows, page_size, step)))]
pub fn roster_step(pending: bool, rows: usize, page_size: u32) -> RosterStep {
    if !pending {
        RosterStep::Complete
    } else if revive_agent_slot_available(rows, page_size) {
        RosterStep::Conflict
    } else {
        RosterStep::ReadNext
    }
}
