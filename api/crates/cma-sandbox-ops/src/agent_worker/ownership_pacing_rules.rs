#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ownership_pacing_rules_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnershipObservation {
    Missing,
    Stopped,
    Deleted,
    Failed,
    InProgress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnershipFinishPlan {
    DetachThenHandoff,
    DetachThenBackgroundHandoff,
}

// Rule — CLAUDE.md §5, The database is the only authority. Work in progress retains its current owner. A settled missing/stopped/deleted Agent may hand off after detachment, and Failed owns background finality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_finish_rule(observed, result)))]
pub fn ownership_finish_plan(observed: OwnershipObservation) -> Option<OwnershipFinishPlan> {
    match observed {
        OwnershipObservation::InProgress => None,
        OwnershipObservation::Failed => Some(OwnershipFinishPlan::DetachThenBackgroundHandoff),
        OwnershipObservation::Missing
        | OwnershipObservation::Stopped
        | OwnershipObservation::Deleted => Some(OwnershipFinishPlan::DetachThenHandoff),
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. A deferred background retry can apply only to observed live startup/session work with neither Stop nor Delete intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_defer_rule(live, stopping, deleted, result)))]
pub fn allows_background_ownership_delay(live: bool, stopping: bool, deleted: bool) -> bool {
    live && !stopping && !deleted
}
