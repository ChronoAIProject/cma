//! Decide the next action for an admitted Agent Create operation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_create_end_spec.rs");

/// Clock observations supplied by the store and the retained operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreateClock {
    pub store_ms: i64,
    pub high_water_ms: i64,
}

/// The stage reached by the retained operation and its admitted children.
/// Startup begins once the Workspace is ready and the Agent has been admitted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateStage {
    Preparation,
    ParentReadiness,
    AgentStartup,
}

/// The eligible pre-allocation quota refusal, counted separately from attempts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaRetry {
    First,
    Second,
}

/// The exact owner action that can unblock Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateOwnerWait<C, R> {
    Connection(C),
    RepositoryAccess(R),
}

/// Outcome retained for the current checkpoint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateOutcome<C, R, E> {
    Pending,
    Unavailable,
    QuotaRefusal(QuotaRetry),
    OwnerAction(CreateOwnerWait<C, R>),
    Permanent(E),
}

/// Exact-origin child evidence after crediting any newly verified checkpoint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateChildReadback {
    /// The authoritative child state is unavailable or incomplete.
    Inconclusive,
    /// An authoritative read found neither success nor uncredited progress.
    NoUncreditedProgress,
    /// An exact child read confirmed committed success.
    VerifiedSuccess,
}

/// The reason selected for terminal settlement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateFailure<E> {
    Permanent(E),
    TimedOut(CreateStage),
}

/// Durable progress and the current outcome are relevant only while open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatePhase<C, R, E> {
    Open {
        stage: CreateStage,
        checkpoint_ms: Option<i64>,
        outcome: CreateOutcome<C, R, E>,
        child: CreateChildReadback,
    },
    Settling(CreateFailure<E>),
    Closed,
}

/// The action for a retained, successful, or still-open operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateWait {
    Replay,
    PublishSuccess,
    ReconcileOnly,
    Continue { deadline_ms: i64 },
}

/// The next Create action. Park carries the exact owner block without a deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateDecision<C, R, E> {
    KeepWaiting(CreateWait),
    Park(CreateOwnerWait<C, R>),
    RetryAt(i64),
    FailTerminal(CreateFailure<E>),
}

/// Select one action from the retained phase, the credited checkpoint and the latest readback.
///
/// The caller supplies the current outcome after discarding any evidence superseded by progress.
/// An inconclusive readback cannot authorize terminal failure of an open operation.
/// Rule — Closed replay, the sealed reason, verified success and indefinite owner waits precede machine expiry, reconciliation and bounded retries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_create_end_result(
    admitted_ms, clock, attempts, phase, result,
)))]
pub fn decide_agent_create<C, R, E>(
    admitted_ms: i64,
    clock: CreateClock,
    attempts: u32,
    phase: CreatePhase<C, R, E>,
) -> CreateDecision<C, R, E> {
    let (stage, checkpoint_ms, outcome, child) = match phase {
        CreatePhase::Closed => return CreateDecision::KeepWaiting(CreateWait::Replay),
        CreatePhase::Settling(sealed) => return CreateDecision::FailTerminal(sealed),
        CreatePhase::Open {
            stage,
            checkpoint_ms,
            outcome,
            child,
        } => (stage, checkpoint_ms, outcome, child),
    };

    if matches!(child, CreateChildReadback::VerifiedSuccess) {
        return CreateDecision::KeepWaiting(CreateWait::PublishSuccess);
    }

    let progress_ms = match checkpoint_ms {
        Some(checkpoint) if checkpoint > admitted_ms => checkpoint,
        _ => admitted_ms,
    };
    let observed_ms = if clock.store_ms > clock.high_water_ms {
        clock.store_ms
    } else {
        clock.high_water_ms
    };
    let now_ms = if observed_ms > progress_ms {
        observed_ms
    } else {
        progress_ms
    };
    let budget_ms = match stage {
        CreateStage::Preparation | CreateStage::ParentReadiness => 600_000,
        CreateStage::AgentStartup => 180_000,
    };
    let deadline_wide = progress_ms as i128 + budget_ms;
    let deadline_ms = if deadline_wide > i64::MAX as i128 {
        i64::MAX
    } else {
        deadline_wide as i64
    };

    let retry_or_failure = match outcome {
        CreateOutcome::OwnerAction(block) => return CreateDecision::Park(block),
        CreateOutcome::Permanent(reason) => Err(CreateFailure::Permanent(reason)),
        _ if now_ms >= deadline_ms => Err(CreateFailure::TimedOut(stage)),
        CreateOutcome::Unavailable => Ok(match attempts {
            0 | 1 => 5_000,
            2 => 10_000,
            3 => 20_000,
            4 => 40_000,
            _ => 60_000,
        }),
        CreateOutcome::QuotaRefusal(QuotaRetry::First) => Ok(5_000),
        CreateOutcome::QuotaRefusal(QuotaRetry::Second) => Ok(10_000),
        CreateOutcome::Pending => {
            return CreateDecision::KeepWaiting(CreateWait::Continue { deadline_ms });
        }
    };

    match retry_or_failure {
        Err(reason) => {
            if matches!(child, CreateChildReadback::NoUncreditedProgress) {
                CreateDecision::FailTerminal(reason)
            } else {
                CreateDecision::KeepWaiting(CreateWait::ReconcileOnly)
            }
        }
        Ok(delay_ms) => {
            let retry_wide = now_ms as i128 + delay_ms;
            CreateDecision::RetryAt(if retry_wide < deadline_ms as i128 {
                retry_wide as i64
            } else {
                deadline_ms
            })
        }
    }
}
