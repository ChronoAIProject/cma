//! Pure scheduling and settlement decisions for admitted Agent creation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("agent_create_spec.rs");

/// The machine gate currently awaiting durable progress.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreateStage {
    Preparation,
    ParentReadiness,
    AgentReadiness,
}

/// Evidence from reading the operation's exact children before settlement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreateReadback {
    Inconclusive,
    CurrentAndIncomplete,
}

/// The reason carried into settlement and repeated on subsequent claims.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreateFailure<Refusal> {
    Refused(Refusal),
    Stalled(AgentCreateStage),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreatePhase<Refusal> {
    Open {
        stage: AgentCreateStage,
        progress_at_ms: i64,
        readback: AgentCreateReadback,
    },
    Settling(AgentCreateFailure<Refusal>),
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreateOwnerAction {
    Connection,
    RepositoryAccess,
}

/// A projected outcome for the current checkpoint. A newer checkpoint clears obsolete outcomes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreateOutcome<Agent, Refusal> {
    Pending,
    Unavailable,
    FirstQuotaRetry,
    SecondQuotaRetry,
    OwnerAction(AgentCreateOwnerAction),
    PermanentRefusal(Refusal),
    VerifiedSuccess(Agent),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreateWait<Agent> {
    Replay,
    PublishSuccess(Agent),
    /// Release the claim. Only an owner action or a terminal event can wake it.
    Parked(AgentCreateOwnerAction),
    /// Read exact child evidence under custody, with forward effects paused.
    ReconcileOnly,
    ContinueUntil(i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentCreateEnd<Agent, Refusal> {
    RetryAt(i64),
    FailTerminal(AgentCreateFailure<Refusal>),
    KeepWaiting(AgentCreateWait<Agent>),
}

/// Choose one action using database time already bounded by the durable clock high-water mark.
/// The caller credits newly verified progress before calling and guards the readback through sealing.
// Rule — Park owner waits without a deadline. Machine work can fail only with conclusive readback. Retry stays within the current progress window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_create_end_result(admitted_at_ms, now_ms, attempts, outcome, phase, result)))]
pub fn decide_agent_create<Agent, Refusal>(
    admitted_at_ms: i64,
    now_ms: i64,
    attempts: u32,
    outcome: AgentCreateOutcome<Agent, Refusal>,
    phase: AgentCreatePhase<Refusal>,
) -> AgentCreateEnd<Agent, Refusal> {
    use AgentCreateEnd::{FailTerminal, KeepWaiting, RetryAt};
    use AgentCreateWait::{ContinueUntil, Parked, PublishSuccess, ReconcileOnly, Replay};

    let (stage, checkpoint, readback) = match phase {
        AgentCreatePhase::Open {
            stage,
            progress_at_ms,
            readback,
        } => (stage, progress_at_ms, readback),
        AgentCreatePhase::Settling(reason) => return FailTerminal(reason),
        AgentCreatePhase::Closed => return KeepWaiting(Replay),
    };

    let outcome = match outcome {
        AgentCreateOutcome::VerifiedSuccess(agent) => return KeepWaiting(PublishSuccess(agent)),
        AgentCreateOutcome::OwnerAction(action) => return KeepWaiting(Parked(action)),
        machine => machine,
    };
    let anchor = if admitted_at_ms >= checkpoint {
        admitted_at_ms
    } else {
        checkpoint
    };
    let now = if now_ms >= anchor { now_ms } else { anchor };
    let budget = match stage {
        AgentCreateStage::AgentReadiness => 180_000,
        AgentCreateStage::Preparation | AgentCreateStage::ParentReadiness => 600_000,
    };
    let deadline = crate::fenced_timeout::saturate_timestamp(i128::from(anchor) + budget);
    let outcome = match outcome {
        AgentCreateOutcome::PermanentRefusal(refusal) => Err(AgentCreateFailure::Refused(refusal)),
        _ if now >= deadline => Err(AgentCreateFailure::Stalled(stage)),
        pending => Ok(pending),
    };
    let outcome = match outcome {
        Ok(pending) => pending,
        Err(reason) => {
            return match readback {
                AgentCreateReadback::Inconclusive => KeepWaiting(ReconcileOnly),
                AgentCreateReadback::CurrentAndIncomplete => FailTerminal(reason),
            };
        }
    };
    let delay = match outcome {
        AgentCreateOutcome::Unavailable => match attempts {
            0 | 1 => 5_000,
            2 => 10_000,
            3 => 20_000,
            4 => 40_000,
            _ => 60_000,
        },
        AgentCreateOutcome::FirstQuotaRetry => 5_000,
        AgentCreateOutcome::SecondQuotaRetry => 10_000,
        _ => return KeepWaiting(ContinueUntil(deadline)),
    };
    let wake = crate::fenced_timeout::saturate_timestamp(i128::from(now) + i128::from(delay));
    RetryAt(if wake <= deadline { wake } else { deadline })
}
