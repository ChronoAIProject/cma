//! Admission, task completion and shutdown decisions for the revocation sweep.

use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sweep_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanPlan {
    Start,
    WakeAtScan,
    Wait,
}

// Rule — Admit discovery only with room, an empty queue and no discovery child. Keep its earliest wake.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_scan_rule(discovering, queued, active, limit, time, result)))]
pub fn sweep_scan(
    discovering: bool,
    queued: usize,
    active: usize,
    limit: usize,
    time: Ordering,
) -> ScanPlan {
    if discovering || queued != 0 || active >= limit {
        ScanPlan::Wait
    } else if matches!(time, Ordering::Less) {
        ScanPlan::WakeAtScan
    } else {
        ScanPlan::Start
    }
}

// Rule — Keep each task slot inside the original concurrency limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_slot_rule(active, limit, result)))]
pub fn sweep_slot(active: usize, limit: usize) -> bool {
    active < limit
}

// Rule — Keep the original reconciliation guard while children remain and acquire it only when missing.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconciliationGuard {
    Release,
    Acquire,
    Keep,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_guard_rule(active, held, result)))]
pub fn sweep_guard(active: usize, held: bool) -> ReconciliationGuard {
    if active == 0 {
        ReconciliationGuard::Release
    } else if held {
        ReconciliationGuard::Keep
    } else {
        ReconciliationGuard::Acquire
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepPhase<Deadline> {
    Open,
    Draining(Deadline),
    Aborted,
    Closed,
}

// Rule — A late discovery reply can replace the page only while the sweep is open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_accept_page_rule(phase, result)))]
pub fn sweep_accept_page<Deadline>(phase: &SweepPhase<Deadline>) -> bool {
    matches!(phase, SweepPhase::Open)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ChildOutput<Page, Progress> {
    Discovery(Page),
    Reconciliation(Progress),
}

// Rule — Preserve the exact page or discovery error from the matching child kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_discovery_output_rule(output, unknown, result)))]
pub fn sweep_discovery_output<Page, Progress, Error>(
    output: Option<ChildOutput<Result<Page, Error>, Progress>>,
    unknown: Error,
) -> Result<Page, Error> {
    match output {
        Some(ChildOutput::Discovery(observed)) => observed,
        _ => Err(unknown),
    }
}

// Rule — Preserve the exact result for a reconciliation child. A missing or mismatched answer is unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_reconciliation_output_rule(output, unknown, result)))]
pub fn sweep_reconciliation_output<Page, Progress, Error>(
    output: Option<ChildOutput<Page, Result<Progress, Error>>>,
    unknown: Error,
) -> Result<Progress, Error> {
    match output {
        Some(ChildOutput::Reconciliation(observed)) => observed,
        _ => Err(unknown),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SweepStatus {
    Shutdown,
    Slots,
    Discovering,
    Idle,
}

// Rule — Closed or signalled shutdown wins before reporting slot capacity and discovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_status_rule(signalled, connected, active, limit, discovery, result)))]
pub fn sweep_status(
    signalled: bool,
    connected: bool,
    active: usize,
    limit: usize,
    discovery: bool,
) -> SweepStatus {
    if signalled || !connected {
        SweepStatus::Shutdown
    } else if active >= limit {
        SweepStatus::Slots
    } else if discovery {
        SweepStatus::Discovering
    } else {
        SweepStatus::Idle
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainPlan<Deadline> {
    Begin,
    WaitBeforeDeadline(Deadline),
    JoinAborted,
    AlreadyClosed,
}

// Rule — Start a single drain and preserve whether deadline handling already aborted its children.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_drain_rule(phase, result)))]
pub fn sweep_drain<Deadline>(phase: SweepPhase<Deadline>) -> DrainPlan<Deadline> {
    match phase {
        SweepPhase::Open => DrainPlan::Begin,
        SweepPhase::Draining(deadline) => DrainPlan::WaitBeforeDeadline(deadline),
        SweepPhase::Aborted => DrainPlan::JoinAborted,
        SweepPhase::Closed => DrainPlan::AlreadyClosed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepOutcome {
    Idle,
    Effective,
    Pending,
    Error,
    Unknown,
}

// Rule — Successful discovery means idle only for an empty page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_discovery_outcome_rule(count, result)))]
pub fn sweep_discovery_outcome(count: usize) -> SweepOutcome {
    if count == 0 {
        SweepOutcome::Idle
    } else {
        SweepOutcome::Effective
    }
}

// Rule — Report a lost or uncertain reconciliation separately from a definite failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_failure_outcome_rule(unknown, result)))]
pub fn sweep_failure_outcome(unknown: bool) -> SweepOutcome {
    if unknown {
        SweepOutcome::Unknown
    } else {
        SweepOutcome::Error
    }
}


// Rule — A spare slot may spawn only the exact popped operation whose insertion succeeded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_claim_rule(active, limit, operation, inserted, result)))]
pub fn sweep_claim<Id>(active: usize, limit: usize, operation: Id, inserted: bool) -> Option<Id> {
    if sweep_slot(active, limit) && inserted {
        Some(operation)
    } else {
        None
    }
}

// Rule — A discovered operation is excluded when its identity occurs anywhere in the active set.
#[cfg_attr(verus_keep_ghost, verus_spec(absent => ensures sweep_unclaimed_rule(active@, operation, absent)))]
pub fn sweep_unclaimed(active: &[&str], operation: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= active.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] active@[i])@ != operation@,
        decreases active.len() - index,
    ))]
    while index < active.len() {
        if active[index] == operation {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Return one admission answer per discovery row in its original queue order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_discovery_mask_rule(page@, active@, result@)))]
pub fn sweep_discovery_mask(page: &[&str], active: &[&str]) -> Vec<bool> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= page.len(),
            selected@.len() == index,
            forall |i: int| 0 <= i < index ==>
                sweep_unclaimed_rule(active@, page@[i], #[trigger] selected@[i]),
        decreases page.len() - index,
    ))]
    while index < page.len() {
        selected.push(sweep_unclaimed(active, page[index]));
        index += 1;
    }
    selected
}
