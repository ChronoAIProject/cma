//! Durable attempt counts determine retry pacing without changing work records.
use std::time::Duration;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_retry_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkRetryClass {
    /// An admitted operation is waiting for initial readiness or reconnection.
    Interactive,
    /// Cleanup and maintenance retain pending work even after their budget ends.
    Maintenance,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkRetryFailure {
    Waiting,
    Transient,
    ExternalAction,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl WorkRetryFailure {
    /// Rule — Use the stable telemetry label for the failure class.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_failure_label(self, result)))]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Transient => "transient",
            Self::ExternalAction => "external_action",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkRetryDecision {
    pub delay: Duration,
    pub parked: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORK_RETRY_BUDGET: u32 = 12;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORK_RETRY_EXTERNAL_BUDGET: u32 = 3;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const PROBE_SECONDS: u64 = 30 * 60;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NANOS_PER_SECOND: u128 = 1_000_000_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NORMAL_LIMIT_NANOS: u128 = 300 * NANOS_PER_SECOND;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PROBE_NANOS: u128 = PROBE_SECONDS as u128 * NANOS_PER_SECOND;

pub const WORK_RETRY_PROBE_INTERVAL: Duration = Duration::from_secs(PROBE_SECONDS);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl WorkRetryFailure {
    /// Rule — External action gets three maintenance attempts. Other failures get twelve.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_failure_budget(self, result)))]
    pub const fn retry_budget(self) -> u32 {
        match self {
            Self::ExternalAction => WORK_RETRY_EXTERNAL_BUDGET,
            Self::Waiting | Self::Transient => WORK_RETRY_BUDGET,
        }
    }
}

/// `attempts` is the persisted count before publishing this failed attempt.
/// The caller retains the claim and records the chosen due time atomically.
/// Advancing or scheduling new work resets that count through the existing model.
// formal: core — Resolve the failure budget and convert Duration into exact nanoseconds and back. | work_retry::work_retry_nanos
pub fn work_retry_policy(
    class: WorkRetryClass,
    failure: WorkRetryFailure,
    attempts: u32,
    base: Duration,
) -> WorkRetryDecision {
    let (delay, parked) =
        work_retry_nanos(class, failure.retry_budget(), attempts, base.as_nanos());
    WorkRetryDecision {
        delay: Duration::new(
            (delay / NANOS_PER_SECOND) as u64,
            (delay % NANOS_PER_SECOND) as u32,
        ),
        parked,
    }
}

/// Rule — Exhausted maintenance parks. Other work backs off within its delay cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures work_retry_nanos_result(class, budget, attempts, base, result),
))]
pub fn work_retry_nanos(
    class: WorkRetryClass,
    budget: u32,
    attempts: u32,
    base: u128,
) -> (u128, bool) {
    if matches!(class, WorkRetryClass::Maintenance) && attempts >= budget {
        return (PROBE_NANOS.max(base), true);
    }
    let elapsed = match class {
        WorkRetryClass::Interactive => attempts.saturating_sub(2),
        WorkRetryClass::Maintenance => attempts,
    };
    let multiplier = match elapsed {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        _ => 16,
    };
    if base >= NORMAL_LIMIT_NANOS {
        (base, false)
    } else {
        ((base * multiplier).min(NORMAL_LIMIT_NANOS), false)
    }
}
