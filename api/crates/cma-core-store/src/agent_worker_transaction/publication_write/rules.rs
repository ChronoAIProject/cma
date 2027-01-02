//! Decide where one worker publication writes its log and which lease its write still needs.

use crate::{
    agent_log_segments::writer_plan::capacity::AppendCapacity,
    agent_worker_capacity::rules::CapacityLog,
};
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Where one publication writes its log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedLog<T> {
    /// The staged segments that this publication adopts.
    Adopted(T),
    Segmented,
    Legacy,
}

/// The lease whose end the server still compares with its own time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveLease {
    Work,
    Restart,
}

// Rule — A staged log is adopted. Without one the stored format of the Agent names the log.
#[cfg_attr(verus_keep_ghost, verus_spec(log => ensures published_log_rule(staged, segmented, log)))]
pub fn published_log<T>(staged: Option<T>, segmented: bool) -> PublishedLog<T> {
    match staged {
        Some(staged) => PublishedLog::Adopted(staged),
        None if segmented => PublishedLog::Segmented,
        None => PublishedLog::Legacy,
    }
}

// Rule — A publication interrupts a turn exactly when its first entry says so.
#[cfg_attr(verus_keep_ghost, verus_spec(interrupts => ensures interrupted_turn_rule(first, interrupts)))]
pub fn interrupted_turn(first: Option<CapacityLog<'_>>) -> bool {
    matches!(first, Some(CapacityLog::TurnInterrupted))
}

// Rule — A publication without a runtime effect needs the work lease. Another one of a restarting Agent needs the lease of the restart, and another interrupted turn needs the work lease.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures write_lease_rule(interrupts, current, effect_free, lease)))]
pub fn live_lease(interrupts: bool, current: AgentStatus, effect_free: bool) -> Option<LiveLease> {
    if effect_free {
        Some(LiveLease::Work)
    } else if matches!(current, AgentStatus::Restarting) {
        Some(LiveLease::Restart)
    } else if interrupts {
        Some(LiveLease::Work)
    } else {
        None
    }
}

// Rule — Only a full log sends a Stop to the reserve of a Delete, and only when its evidence allows that reserve.
#[cfg_attr(verus_keep_ghost, verus_spec(uses => ensures delete_reserve_rule(full, allowed, uses)))]
pub fn uses_delete_reserve(full: bool, allowed: bool) -> bool {
    full && allowed
}

// Rule — A startup that ends as failed may use the reserve of a stop. Another one stays in the ordinary space.
#[cfg_attr(verus_keep_ghost, verus_spec(space => ensures startup_space_rule(next, space)))]
pub fn startup_space(next: AgentStatus) -> AppendCapacity {
    if matches!(next, AgentStatus::Failed) {
        AppendCapacity::StopOrFailure
    } else {
        AppendCapacity::Normal
    }
}
