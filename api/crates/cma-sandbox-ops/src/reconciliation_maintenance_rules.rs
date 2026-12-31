//! Select the next maintenance phase and qualify its observed page.

use crate::rules::Phase;
use crate::sandbox::reconciliation_checkpoint::{prove_less_order, startup_page_end};
use cma_types::content_digest::order::compare;
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_maintenance_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaintenanceProfileRoute {
    Reconcile,
    ManualUpdate,
    Skip,
}

// Rule — Only unheld candidates reconcile profiles. The two existing hold exceptions allow only an explicit update.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures maintenance_profile_route_rule(held, manual, own_only, route)))]
pub fn maintenance_profile_route(
    held: bool,
    manual: bool,
    own_only: bool,
) -> MaintenanceProfileRoute {
    if !held {
        MaintenanceProfileRoute::Reconcile
    } else if maintenance_hold_allows(held, manual, own_only) {
        MaintenanceProfileRoute::ManualUpdate
    } else {
        MaintenanceProfileRoute::Skip
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaintenancePause {
    Disabled,
    SpendStop,
    Inactivity(u64),
}

// Rule — Platform spend stop takes precedence over the optional inactivity threshold.
#[cfg_attr(verus_keep_ghost, verus_spec(pause => ensures maintenance_pause_rule(stop, threshold, pause)))]
pub fn maintenance_pause(stop: bool, threshold: Option<u64>) -> MaintenancePause {
    if stop {
        MaintenancePause::SpendStop
    } else {
        match threshold {
            Some(seconds) => MaintenancePause::Inactivity(seconds),
            None => MaintenancePause::Disabled,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MANUAL_UPDATE_CONFLICT_ATTEMPTS: usize = 3;

// Rule — A concurrent write consumes one attempt. Attempt three is the last retry diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures maintenance_conflict_retry_rule(attempt, retry)))]
pub fn maintenance_conflict_retry(attempt: usize) -> bool {
    attempt < MANUAL_UPDATE_CONFLICT_ATTEMPTS
}

// Rule — A disabled inactivity policy supplies no threshold; an enabled one forwards the exact value.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures maintenance_inactivity_threshold_rule(enabled, threshold, selected)))]
pub fn maintenance_inactivity_threshold(enabled: bool, threshold: u64) -> Option<u64> {
    if enabled {
        Some(threshold)
    } else {
        None
    }
}

// Rule — Continue with the next retained candidate or return to discovery when the queue is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures maintenance_candidate_phase_rule(remaining, phase)))]
pub fn maintenance_candidate_phase(remaining: usize) -> Phase {
    if remaining == 0 {
        Phase::Candidates
    } else {
        Phase::Profiles
    }
}

// Rule — A hold may reach the explicit update route only through the existing manual or own-only exception.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures maintenance_hold_allows_rule(held, manual, own_only, allowed)))]
pub fn maintenance_hold_allows(held: bool, manual: bool, own_only: bool) -> bool {
    !held || manual || own_only
}

// Rule — If the explicit update has no work, leave the candidate queued for inactivity admission.
#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures maintenance_try_inactivity_rule(consumed, keep)))]
pub fn maintenance_try_inactivity(consumed: bool) -> bool {
    !consumed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaintenancePageRefusal {
    Unordered,
    InvalidContinuation,
}

// Rule — A maintenance page must advance in strict ID order before checking its length and continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_page_rule(previous, ids, limit, next, result)))]
pub fn maintenance_page(
    previous: Option<&str>,
    ids: &[&str],
    limit: u16,
    next: Option<&str>,
) -> Result<(), MaintenancePageRefusal> {
    let mut last = previous;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        last == if index == 0 { previous } else { Some(ids@[index - 1]) },
        forall|i: int| 0 <= i < index ==> #[trigger] maintenance_row_advances(previous, ids@, i),
    ))]
    for index in 0..ids.len() {
        let id = ids[index];
        if let Some(prior) = last {
            let left = prior.as_bytes();
            let right = id.as_bytes();
            let order = compare(left, right);
            prove_less_order!(left, right, order);
            if !matches!(order, Ordering::Less) {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!maintenance_row_advances(previous, ids@, index as int));
                    assert(exists|i: int| 0 <= i < ids@.len()
                        && !#[trigger] maintenance_row_advances(previous, ids@, i));
                }
                return Err(MaintenancePageRefusal::Unordered);
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(maintenance_row_advances(previous, ids@, index as int)); }
        last = Some(id);
    }
    if !startup_page_end(ids.len(), limit, last, next) {
        return Err(MaintenancePageRefusal::InvalidContinuation);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MaintenanceRead<T> {
    Missing,
    Quarantined,
    Present(T),
}

// Rule — A missing row leaves idle admission eligible. Quarantine consumes the candidate. Preserve a present row for authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_read_disposition_rule(observed, result)))]
pub fn maintenance_read_disposition<T>(observed: MaintenanceRead<T>) -> Result<T, bool> {
    match observed {
        MaintenanceRead::Missing => Err(false),
        MaintenanceRead::Quarantined => Err(true),
        MaintenanceRead::Present(sandbox) => Ok(sandbox),
    }
}

// Rule — Platform spend stop lets the candidate reach only the idle-pause phase. Otherwise continue the manual update.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures maintenance_update_phase_rule(spend_stop, phase)))]
pub fn maintenance_update_phase(spend_stop: bool) -> Phase {
    if spend_stop {
        Phase::IdlePause
    } else {
        Phase::ManualUpdate
    }
}
