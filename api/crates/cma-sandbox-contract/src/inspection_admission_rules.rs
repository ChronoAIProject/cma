//! Rules for the original inspection barrier and native fallback modes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inspection_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InspectionMode<T> {
    Ready,
    Pending(T),
    OwnerReopen,
    PublisherReopen,
    InitialInstall,
    ClaimedAgentStart,
}

// Rule — Only pending admission has a watch; preserve the original borrowed watch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_pending_rule(mode, result)))]
pub fn inspection_pending<T>(mode: &InspectionMode<T>) -> Option<&T> {
    match mode {
        InspectionMode::Pending(watch) => Some(watch),
        _ => None,
    }
}

// Rule — Consolidated fallback belongs to the four admitted effect modes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_fallback_rule(mode, result)))]
pub fn inspection_fallback<T>(mode: &InspectionMode<T>) -> bool {
    matches!(
        mode,
        InspectionMode::OwnerReopen
            | InspectionMode::PublisherReopen
            | InspectionMode::InitialInstall
            | InspectionMode::ClaimedAgentStart
    )
}

// Rule — Immediate admission is ready; pending admission reflects the observed watch value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_ready_rule(observed, result)))]
pub fn inspection_ready(observed: Option<bool>) -> bool {
    match observed {
        Some(ready) => ready,
        None => true,
    }
}
