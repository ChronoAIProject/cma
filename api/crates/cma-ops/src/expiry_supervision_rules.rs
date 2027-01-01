//! Exact local scheduling and reporting for the Home Backup expiry worker.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("expiry_supervision_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpiryTiming {
    pub tick_seconds: u64,
    pub drain_seconds: u64,
    pub burst_attempts: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpiryPendingWork {
    pub phase: &'static str,
    pub join_child: bool,
    pub spawn_child: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExpiryObservation {
    Inventory(Result<(), ()>),
    Reconciliation(Result<bool, ()>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpiryMetric {
    pub phase: &'static str,
    pub outcome: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpiryReport {
    pub metric: Option<ExpiryMetric>,
    pub warning: Option<&'static str>,
    pub continue_burst: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(timing => ensures expiry_supervision_timing_rule(timing)))]
pub fn expiry_supervision_timing() -> ExpiryTiming {
    ExpiryTiming {
        tick_seconds: 5,
        drain_seconds: 3,
        burst_attempts: 20,
    }
}

/// A child remains owned by the JoinSet until its completion has been joined.
#[cfg_attr(verus_keep_ghost, verus_spec(work => ensures expiry_pending_work_rule(children, work)))]
pub fn expiry_pending_work(children: usize) -> ExpiryPendingWork {
    if children == 0 {
        ExpiryPendingWork {
            phase: "idle_scan",
            join_child: false,
            spawn_child: true,
        }
    } else {
        ExpiryPendingWork {
            phase: "reconciliation",
            join_child: true,
            spawn_child: false,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(stop => ensures expiry_supervision_stop_rule(signal, stop)))]
pub fn expiry_supervision_stop(signal: Option<bool>) -> bool {
    !matches!(signal, Some(false))
}

/// An incomplete inventory page leaves the durable reconciliation burst eligible.
#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures expiry_supervision_report_rule(observation, report)))]
pub fn expiry_supervision_report(observation: ExpiryObservation) -> ExpiryReport {
    match observation {
        ExpiryObservation::Inventory(Ok(())) => ExpiryReport {
            metric: None,
            warning: None,
            continue_burst: true,
        },
        ExpiryObservation::Inventory(Err(())) => ExpiryReport {
            metric: Some(ExpiryMetric {
                phase: "orphan_inventory",
                outcome: "error",
            }),
            warning: Some(
                "home backup orphan discovery remains incomplete; durable deletions continue",
            ),
            continue_burst: true,
        },
        ExpiryObservation::Reconciliation(Ok(attempted)) => ExpiryReport {
            metric: Some(ExpiryMetric {
                phase: "execution",
                outcome: if attempted { "attempted" } else { "idle" },
            }),
            warning: None,
            continue_burst: attempted,
        },
        ExpiryObservation::Reconciliation(Err(())) => ExpiryReport {
            metric: Some(ExpiryMetric {
                phase: "execution",
                outcome: "error",
            }),
            warning: Some("home backup expiry will retry with durable authority"),
            continue_burst: false,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(warning => ensures expiry_child_warning_rule(joined, warning)))]
pub fn expiry_child_warning<Error>(joined: Option<Result<(), Error>>) -> Option<&'static str> {
    match joined {
        Some(Err(_)) => Some("home backup expiry child terminated; durable authority is retained"),
        _ => None,
    }
}

/// A completed drain leaves no child to abort. A timed-out drain shuts down the set.
#[cfg_attr(verus_keep_ghost, verus_spec(abort => ensures expiry_stop_children_rule(drain, abort)))]
pub fn expiry_stop_children<Error>(drain: Result<(), Error>) -> bool {
    matches!(drain, Err(_))
}
