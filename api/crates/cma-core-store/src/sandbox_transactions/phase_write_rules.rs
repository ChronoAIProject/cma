//! Decide how one attempt of a lifecycle phase write ends and what is measured.

use cma_operation_runner::fenced_timeout::Confirmed;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("phase_write_rules_spec.rs");

/// The measured end of one lifecycle transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasuredOutcome {
    Committed,
    ConfirmedByReadback,
    Refused,
    Aborted,
    Unconfirmed,
}

/// One result of the start, the write or the commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseResult {
    StartFailed { transient: bool },
    Applied,
    Replayed,
    Refused,
    WriteFailed { transient: bool },
    Committed,
    CommitAborted,
    CommitUnknown,
    CommitFailed,
}

/// Rule — An applied write, a replayed one and a refusal stay apart. Only a failure of the driver can be transient. A refusal of the store never is.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires written is Err && written->Err_0 is Some ==> crate::rules::answers_one_result_to(transient, written->Err_0->0),
    ensures write_result_rule(written, transient, result)
))]
pub fn write_result<T, D>(
    written: Result<&Confirmed<T>, Option<D>>,
    transient: impl FnOnce(D) -> bool,
) -> PhaseResult {
    match written {
        Ok(Confirmed::Applied(_)) => PhaseResult::Applied,
        Ok(Confirmed::Replayed(_)) => PhaseResult::Replayed,
        Ok(Confirmed::StaleFence | Confirmed::Superseded) => PhaseResult::Refused,
        Err(Some(error)) => PhaseResult::WriteFailed {
            transient: transient(error),
        },
        Err(None) => PhaseResult::WriteFailed { transient: false },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseNext {
    /// Commit the applied write.
    Commit,
    /// Return the confirmed write.
    Publish,
    /// Return the open session, so that the caller reads the commit back.
    ReadBack,
    /// Abort and return the known answer.
    Answer,
    /// Start another attempt.
    Retry,
    /// Return the error.
    Refuse,
}

/// Rule — Only an applied write is committed. Only a transient failure with no commit starts another attempt. An unknown commit is never repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures phase_next_rule(result, next)))]
pub fn phase_next(result: PhaseResult) -> PhaseNext {
    match result {
        PhaseResult::Applied => PhaseNext::Commit,
        PhaseResult::Committed => PhaseNext::Publish,
        PhaseResult::CommitUnknown => PhaseNext::ReadBack,
        PhaseResult::Replayed | PhaseResult::Refused => PhaseNext::Answer,
        PhaseResult::CommitAborted => PhaseNext::Retry,
        PhaseResult::StartFailed { transient } | PhaseResult::WriteFailed { transient } => {
            if transient {
                PhaseNext::Retry
            } else {
                PhaseNext::Refuse
            }
        }
        PhaseResult::CommitFailed => PhaseNext::Refuse,
    }
}

/// Rule — An attempt that ends here is measured by its known answer. Without one it is unconfirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures phase_outcome_rule(result, outcome)))]
pub fn phase_outcome(result: PhaseResult) -> MeasuredOutcome {
    match result {
        PhaseResult::Committed => MeasuredOutcome::Committed,
        PhaseResult::Replayed => MeasuredOutcome::ConfirmedByReadback,
        PhaseResult::Refused => MeasuredOutcome::Refused,
        PhaseResult::CommitAborted => MeasuredOutcome::Aborted,
        PhaseResult::StartFailed { transient } | PhaseResult::WriteFailed { transient } => {
            if transient {
                MeasuredOutcome::Aborted
            } else {
                MeasuredOutcome::Unconfirmed
            }
        }
        PhaseResult::Applied | PhaseResult::CommitUnknown | PhaseResult::CommitFailed => {
            MeasuredOutcome::Unconfirmed
        }
    }
}

/// Rule — A known answer without a write waits for the reply of its abort.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures abort_awaits_reply_rule(outcome, waits)))]
pub fn abort_awaits_reply(outcome: MeasuredOutcome) -> bool {
    matches!(
        outcome,
        MeasuredOutcome::Refused | MeasuredOutcome::ConfirmedByReadback
    )
}

/// Rule — An abort that MongoDB did not acknowledge is measured as unconfirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(measured => ensures acknowledged_outcome_rule(outcome, acknowledged, measured)))]
pub fn acknowledged_outcome(outcome: MeasuredOutcome, acknowledged: bool) -> MeasuredOutcome {
    if acknowledged {
        outcome
    } else {
        MeasuredOutcome::Unconfirmed
    }
}

/// Rule — A readback measures an unknown commit as confirmed only when it found the write.
#[cfg_attr(verus_keep_ghost, verus_spec(measured => ensures readback_outcome_rule(found, measured)))]
pub fn readback_outcome(found: bool) -> MeasuredOutcome {
    if found {
        MeasuredOutcome::ConfirmedByReadback
    } else {
        MeasuredOutcome::Unconfirmed
    }
}
