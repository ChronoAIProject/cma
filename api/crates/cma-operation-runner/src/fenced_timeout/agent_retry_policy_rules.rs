//! Durable retry pacing and failure selection for Agent cleanup.

use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_retry_policy_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETRY_SECOND_NS: u128 = 1_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETRY_PROBE_NS: u128 = 1_800 * RETRY_SECOND_NS;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkRetryPacing {
    pub delay_ns: u128,
    pub parked: bool,
}

// Rule — Grow the original wait with the durable attempt count, keeping the five-minute cap above the configured floor.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures
    work_retry_backoff_result(base_ns, attempts, delay),
))]
pub fn work_retry_backoff(base_ns: u128, attempts: u32) -> u128 {
    let factor = match attempts {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        _ => 16,
    };
    let five_minutes = 300 * RETRY_SECOND_NS;
    let cap = if base_ns > five_minutes {
        base_ns
    } else {
        five_minutes
    };
    let Some(scaled) = base_ns.checked_mul(factor) else {
        return cap;
    };
    if scaled < cap {
        scaled
    } else {
        cap
    }
}

// Rule — Park exhausted maintenance work. Interactive work keeps its initial grace retries.
#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures
    work_retry_pacing_result(maintenance, external, attempts, base_ns, decision),
))]
pub fn work_retry_pacing(
    maintenance: bool,
    external: bool,
    attempts: u32,
    base_ns: u128,
) -> WorkRetryPacing {
    let budget = if external { 3 } else { 12 };
    if maintenance && attempts >= budget {
        return WorkRetryPacing {
            delay_ns: if base_ns > RETRY_PROBE_NS {
                base_ns
            } else {
                RETRY_PROBE_NS
            },
            parked: true,
        };
    }
    let effective_attempts = if maintenance {
        attempts
    } else if attempts < 2 {
        0
    } else {
        attempts - 2
    };
    WorkRetryPacing {
        delay_ns: work_retry_backoff(base_ns, effective_attempts),
        parked: false,
    }
}

// Rule — Preserve the Agent's runtime-hold or Delete retry floor before using the configured retry policy.
#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures
    agent_retry_pacing_result(status, failure, hold_classes, external, enabled, attempts, base_ns, decision),
))]
pub fn agent_retry_pacing(
    status: AgentStatus,
    failure: &str,
    hold_classes: [&str; 2],
    external: bool,
    enabled: bool,
    attempts: u32,
    base_ns: u128,
) -> WorkRetryPacing {
    let minimum = if failure == hold_classes[0] || failure == hold_classes[1] {
        let floor = 30 * RETRY_SECOND_NS;
        let hold_base = if base_ns > floor { base_ns } else { floor };
        work_retry_backoff(hold_base, attempts)
    } else if matches!(status, AgentStatus::Deleting) {
        work_retry_backoff(base_ns, attempts)
    } else {
        base_ns
    };
    if !enabled {
        return WorkRetryPacing {
            delay_ns: minimum,
            parked: false,
        };
    }
    let maintenance = matches!(status, AgentStatus::Stopping | AgentStatus::Deleting);
    let policy = work_retry_pacing(maintenance, external, attempts, base_ns);
    WorkRetryPacing {
        delay_ns: if policy.delay_ns > minimum {
            policy.delay_ns
        } else {
            minimum
        },
        parked: policy.parked,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupFailureObservation<'a> {
    StaleFence,
    StartupHold,
    LedgerHold,
    Unavailable(&'a str),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupFailureAction {
    StaleFence,
    StartupHold,
    LedgerHold,
    Retry,
    ExternalRetry,
}

// Rule — Keep the stale fence and runtime holds distinct from cleanup retries. Only the two exact replacement diagnostics park on the external budget.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    cleanup_failure_action_result(observed, action),
))]
pub fn cleanup_failure_action(observed: CleanupFailureObservation<'_>) -> CleanupFailureAction {
    match observed {
        CleanupFailureObservation::StaleFence => CleanupFailureAction::StaleFence,
        CleanupFailureObservation::StartupHold => CleanupFailureAction::StartupHold,
        CleanupFailureObservation::LedgerHold => CleanupFailureAction::LedgerHold,
        CleanupFailureObservation::Unavailable(detail)
            if detail == "bound runtime process was replaced; durable recovery is pending"
                || detail == "retiring native runtime process was replaced" =>
        {
            CleanupFailureAction::ExternalRetry
        }
        CleanupFailureObservation::Unavailable(_) | CleanupFailureObservation::Other => {
            CleanupFailureAction::Retry
        }
    }
}
