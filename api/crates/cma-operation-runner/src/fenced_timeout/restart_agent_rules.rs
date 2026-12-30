#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_agent_rules_spec.rs");

/// The Restart timer that expires first; ties belong to the absolute cutoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartTimer {
    ExecutionCutoff { remaining_ms: u64 },
    OpenTimeout,
}

/// Rule — Only an Open timeout strictly shorter than the remaining cutoff wins.
#[cfg_attr(verus_keep_ghost, verus_spec(timer => ensures restart_timer_result(remaining_ms, open_timeout_ns, timer)))]
pub fn restart_timer(remaining_ms: u64, open_timeout_ns: u128) -> RestartTimer {
    let cutoff_ns = u128::from(remaining_ms) * 1_000_000;
    if cutoff_ns <= open_timeout_ns {
        RestartTimer::ExecutionCutoff { remaining_ms }
    } else {
        RestartTimer::OpenTimeout
    }
}

/// Why an existing lifecycle custody watch ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodyLoss {
    Withdrawn,
    Expired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartCustodyAction {
    Rollback,
    StaleFence,
    Retry,
}

/// Rule — At or after the cutoff, a lost watch routes to guarded rollback. Before it, withdrawal and expiry have distinct outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures restart_custody_result(loss, now_ms, cutoff_ms, action)))]
pub fn restart_custody(loss: CustodyLoss, now_ms: i64, cutoff_ms: i64) -> RestartCustodyAction {
    if now_ms >= cutoff_ms {
        return RestartCustodyAction::Rollback;
    }
    match loss {
        CustodyLoss::Withdrawn => RestartCustodyAction::StaleFence,
        CustodyLoss::Expired => RestartCustodyAction::Retry,
    }
}
