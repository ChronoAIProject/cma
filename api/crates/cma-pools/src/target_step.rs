//! Outcomes and retry scheduling for one warm-pool target.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("target_step_spec.rs");

/// What one target evaluation did.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PoolStep {
    /// Durable target and provider observation agree; nothing was written.
    Steady,
    /// A fenced provider reconcile was applied and recorded.
    Converged,
    /// Another member holds an unexpired operation lease.
    Busy,
    /// A newer operation fence or retirement holds the target; nothing was written.
    Superseded,
    /// The provider refused or was unreachable; the failure was recorded.
    Failed(String),
    Activated,
    Draining,
    Removing,
    Retired,
    /// Draining waits for its cooldown to end at this time.
    WaitingUntil(i64),
    /// An idle on-demand cold pool asks to be revisited when its idle TTL ends.
    IdleUntil(i64),
    /// Draining waits for in-flight claims or a lane reference to clear.
    WaitingForClaims,
    /// Physical removal is still in progress at the provider.
    WaitingForProvider,
    /// Another attempt's mutation permit is recorded: no reconcile is
    /// admitted and removal waits until that attempt clears it.
    WaitingForMutation,
    /// A fenced status edge lost to a newer writer.
    Lost,
}

impl PoolStep {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures pool_step_label_rule(self, r)))]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Steady => "steady",
            Self::Converged => "converged",
            Self::Busy => "busy",
            Self::Superseded => "superseded",
            Self::Failed(_) => "failed",
            Self::Activated => "activated",
            Self::Draining => "draining",
            Self::Removing => "removing",
            Self::Retired => "retired",
            Self::WaitingUntil(_) => "waiting_cooldown",
            Self::IdleUntil(_) => "idle_ttl",
            Self::WaitingForClaims => "waiting_claims",
            Self::WaitingForProvider => "waiting_provider",
            Self::WaitingForMutation => "waiting_mutation",
            Self::Lost => "lost",
        }
    }

    /// The time this target next needs attention without any other wakeup.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures pool_step_retry_rule(self, r)))]
    pub fn retry_at_ms(&self) -> Option<i64> {
        match self {
            Self::WaitingUntil(at) | Self::IdleUntil(at) => Some(*at),
            _ => None,
        }
    }
}

/// Choose the original lease deadline for Busy or the timestamp recorded by the outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures target_retry_rule(step, busy_until, r)))]
pub fn target_retry_at_ms<E>(step: &Result<PoolStep, E>, busy_until: Option<i64>) -> Option<i64> {
    match step {
        Ok(PoolStep::Busy) => busy_until,
        Ok(other) => other.retry_at_ms(),
        Err(_) => None,
    }
}

/// Convert a requested revisit to the scheduler's nonnegative, signed-bounded wait.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures target_revisit_wait_rule(now_ms, due_ms, r)))]
pub fn target_revisit_wait_ms(now_ms: i64, due_ms: i64) -> u64 {
    let difference = due_ms as i128 - now_ms as i128;
    if difference <= 0 {
        0
    } else if difference > i64::MAX as i128 {
        i64::MAX as u64
    } else {
        difference as u64
    }
}
