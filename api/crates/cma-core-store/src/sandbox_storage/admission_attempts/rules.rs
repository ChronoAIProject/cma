//! Pure decisions between two attempts of one Sandbox admission.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What one attempt left behind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttemptedAdmission<T, E> {
    /// The transaction did not start. Its starter has cleaned up.
    NotStarted(E),
    Refused(E),
    Written(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttemptEnd<T, E> {
    Commit(T),
    /// No commit is sent. `abort` tells whether a transaction is open.
    Refused {
        abort: bool,
        error: E,
    },
}

/// Rule — Only an attempt that wrote its answer is committed. Every other one keeps its error, and its transaction is aborted when it was started.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures admission_attempt_end_rule(attempted, end)))]
pub fn admission_attempt_end<T, E>(attempted: AttemptedAdmission<T, E>) -> AttemptEnd<T, E> {
    match attempted {
        AttemptedAdmission::NotStarted(error) => AttemptEnd::Refused {
            abort: false,
            error,
        },
        AttemptedAdmission::Refused(error) => AttemptEnd::Refused { abort: true, error },
        AttemptedAdmission::Written(answer) => AttemptEnd::Commit(answer),
    }
}

/// Why an attempt sent no commit. `H` names a prepared Sandbox whose health proof is due.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefusedAdmission<R, E, H> {
    Refused(R),
    /// Another writer already stored a Sandbox with this identity.
    Duplicate,
    /// A health probe still holds the prepared Sandbox.
    LeaseBusy(Option<H>),
    /// The attempt asks for another one, whatever the driver says.
    Repeat(E),
    /// `transient` is the driver's own label.
    Driver {
        transient: bool,
        error: E,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionStep<R, E, H> {
    Finish(R),
    /// Read the admission that is stored already.
    Replay,
    Wait(Option<H>),
    Again(E),
    Unavailable(E),
}

/// Rule — A refusal ends the admission as it is, and a taken identity is answered by the stored admission. Only an error that the attempt or the driver calls repeatable counts as a lost attempt. A busy lease is waited for and is no failure. Every other error ends the admission.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures refused_admission_step_rule(refused, step)))]
pub fn refused_admission_step<R, E, H>(
    refused: RefusedAdmission<R, E, H>,
) -> AdmissionStep<R, E, H> {
    match refused {
        RefusedAdmission::Refused(refusal) => AdmissionStep::Finish(refusal),
        RefusedAdmission::Duplicate => AdmissionStep::Replay,
        RefusedAdmission::LeaseBusy(due) => AdmissionStep::Wait(due),
        RefusedAdmission::Repeat(error) => AdmissionStep::Again(error),
        RefusedAdmission::Driver { transient, error } => {
            if transient {
                AdmissionStep::Again(error)
            } else {
                AdmissionStep::Unavailable(error)
            }
        }
    }
}

/// Rule — One admission asks for at most one health proof.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures first_health_request_rule(due, requested, request)))]
pub fn first_health_request<H>(due: Option<H>, requested: bool) -> Option<H> {
    if requested {
        None
    } else {
        due
    }
}

/// How long an admission may wait for prepared Sandboxes in total, in nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PREPARED_WAIT: u64 = 2_500_000_000;
/// The longest pause between two looks at a busy lease, in nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PREPARED_POLL: u64 = 50_000_000;

/// What an attempt has to know about the ones before it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdmissionAttempt {
    pub wait_for_prepared_lease: bool,
    /// An earlier attempt was lost.
    pub retrying: bool,
}

/// Rule — An attempt may answer that a lease is busy only within two and a half seconds after the start. It is a repeated attempt once another one was lost.
#[cfg_attr(verus_keep_ghost, verus_spec(attempt => ensures admission_attempt_terms_rule(elapsed, failures, attempt)))]
pub fn admission_attempt_terms(elapsed: u64, failures: usize) -> AdmissionAttempt {
    AdmissionAttempt {
        wait_for_prepared_lease: elapsed < PREPARED_WAIT,
        retrying: failures > 0,
    }
}

/// Rule — An admission waits for a busy lease only within two and a half seconds after its start. It looks again after 50 milliseconds, or at the end of that time if this comes first.
#[cfg_attr(verus_keep_ghost, verus_spec(pause => ensures prepared_lease_pause_rule(elapsed, pause)))]
pub fn prepared_lease_pause(elapsed: u64) -> u64 {
    if elapsed >= PREPARED_WAIT {
        return 0;
    }
    let rest = PREPARED_WAIT - elapsed;
    if rest < PREPARED_POLL {
        rest
    } else {
        PREPARED_POLL
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionCommit<E> {
    Created,
    /// The commit stored nothing.
    Again(E),
    /// Only the stored rows can tell whether the commit happened.
    ReadBack(E),
    Unavailable(E),
}

/// Rule — Only an acknowledged commit confirms the admission by itself. A commit without a reply is read back and never repeated. Only a commit that stored nothing is a lost attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures admission_commit_step_rule(resolution, step)))]
pub fn admission_commit_step<E>(resolution: CommitResolution<E>) -> AdmissionCommit<E> {
    match resolution {
        CommitResolution::Committed => AdmissionCommit::Created,
        CommitResolution::Retry(error) => AdmissionCommit::Again(error),
        CommitResolution::Unknown(error) => AdmissionCommit::ReadBack(error),
        CommitResolution::Failed(error) => AdmissionCommit::Unavailable(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadBackSource<S, W> {
    /// The admission that is stored for the same origin.
    Stored(S),
    /// The rows that the attempt wrote.
    Written(W),
    Nothing,
}

/// Rule — The stored admission of the same origin answers first. Only without one are the rows of the attempt compared, and only when it wrote some.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures read_back_source_rule(stored, written, source)))]
pub fn read_back_source<S, W>(stored: Option<S>, written: Option<W>) -> ReadBackSource<S, W> {
    match (stored, written) {
        (Some(stored), _) => ReadBackSource::Stored(stored),
        (None, Some(written)) => ReadBackSource::Written(written),
        (None, None) => ReadBackSource::Nothing,
    }
}

/// The Sandbox that is stored for an admission, and whose rows it stands in.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StoredAdmission<S> {
    /// The rows are the ones that this attempt wrote.
    Own(S),
    Other(S),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SettledCommit<S, R, E> {
    Created { stored: S, receipt: R },
    Existing(S),
    Unknown(E),
}

/// Rule — After a commit without a reply only the own rows of the attempt confirm its receipt. The rows of another admission answer as an existing one, and the receipt is dropped. Without a proof the commit stays unknown and keeps its error.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settled_commit_rule(read, receipt, error, settled)))]
pub fn settled_commit<S, R, E>(
    read: Option<StoredAdmission<S>>,
    receipt: R,
    error: E,
) -> SettledCommit<S, R, E> {
    match read {
        Some(StoredAdmission::Own(stored)) => SettledCommit::Created { stored, receipt },
        Some(StoredAdmission::Other(stored)) => SettledCommit::Existing(stored),
        None => SettledCommit::Unknown(error),
    }
}

/// Rule — The Machine lane serves a Sandbox that includes the Machine runtime. The Agent lane serves every other one.
#[cfg_attr(verus_keep_ghost, verus_spec(lane => ensures serving_lane_rule(machine_included, machine, agent, lane)))]
pub fn serving_lane<L>(machine_included: bool, machine: L, agent: L) -> L {
    if machine_included {
        machine
    } else {
        agent
    }
}
