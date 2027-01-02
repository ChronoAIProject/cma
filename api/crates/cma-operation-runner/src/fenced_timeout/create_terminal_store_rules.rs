//! Decisions shared by the guarded Create terminal writers.

use super::OperationResource;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_terminal_store_rules_spec.rs");

/// The only forward successor uses the executing parent's next revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_forward_revision_result(operation, parent, phase, status, generation, revision, result),
))]
pub fn create_forward_revision(
    operation: &str,
    parent: &str,
    phase: OpExecPhase,
    status: SandboxStatus,
    generation: u64,
    revision: u64,
) -> Option<u64> {
    if operation != parent
        || !matches!(phase, OpExecPhase::Executing)
        || !matches!(status, SandboxStatus::Provisioning)
        || generation != 1
    {
        return None;
    }
    revision.checked_add(1)
}

/// Coordinates from the current claim or from the stored publication attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreatePublicationAttempt<'a> {
    pub operation: &'a str,
    pub member: &'a str,
    pub fence: i64,
    pub epoch: i64,
    pub deadline_ms: i64,
}

/// Whether to inspect the running registry and whether the prior session can end.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateReservationRecovery {
    Invalid,
    Withhold,
    CheckRunning,
    Recover,
}

/// Check custody before sampling the registry. A returned attempt also has to
/// share the original operation and deadline before its session can end.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_reservation_recovery_result(current, earlier, running, result),
))]
pub fn create_reservation_recovery(
    current: CreatePublicationAttempt<'_>,
    earlier: CreatePublicationAttempt<'_>,
    running: Option<bool>,
) -> CreateReservationRecovery {
    use CreateReservationRecovery::{CheckRunning, Invalid, Recover, Withhold};

    if earlier.fence <= 0
        || earlier.epoch <= 0
        || earlier.member.is_empty()
        || earlier.operation.is_empty()
    {
        return Invalid;
    }
    let older = earlier.fence < current.fence
        || (earlier.fence == current.fence
            && earlier.member == current.member
            && earlier.epoch <= current.epoch);
    if !older {
        return Withhold;
    }
    match running {
        None => CheckRunning,
        Some(false)
            if earlier.operation == current.operation
                && earlier.deadline_ms == current.deadline_ms =>
        {
            Recover
        }
        Some(_) => Withhold,
    }
}

/// The old session identifier is trusted only in the driver's single UUID form.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures create_prior_session_shape_result(fields, uuid_width, valid),
))]
pub fn create_prior_session_shape(fields: usize, uuid_width: Option<usize>) -> bool {
    fields == 1 && uuid_width == Some(16)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreatePriorSessionObservation<L> {
    Authority {
        recoverable: bool,
        different_session: Option<L>,
    },
    Ended(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreatePriorSessionAction<L> {
    Withhold,
    End(L),
    Replace,
}

/// A returned attempt under the same session needs no kill. A different
/// eligible session must acknowledge its end before the reservation CAS.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures create_prior_session_action_result(observed, action),
))]
pub fn create_prior_session_action<L>(
    observed: CreatePriorSessionObservation<L>,
) -> CreatePriorSessionAction<L> {
    match observed {
        CreatePriorSessionObservation::Authority {
            recoverable: true,
            different_session: Some(session),
        } => CreatePriorSessionAction::End(session),
        CreatePriorSessionObservation::Authority {
            recoverable: true,
            different_session: None,
        }
        | CreatePriorSessionObservation::Ended(true) => CreatePriorSessionAction::Replace,
        _ => CreatePriorSessionAction::Withhold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreatePublicationGuard<'a, T> {
    BeforeStart {
        held_under_live_custody: bool,
    },
    InSnapshot {
        expected: &'a T,
        observed: Option<&'a T>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreatePublicationGuardStep {
    Start,
    Stage,
    Refuse,
}

/// The live reservation admits transaction start. The transaction's own
/// snapshot must independently retain that same reservation before any writes.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires publication_reservation_one_answer(guard, same),
    ensures create_publication_guard_result(guard, same, step),
))]
pub fn create_publication_guard<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    guard: CreatePublicationGuard<'a, T>,
    same: F,
) -> CreatePublicationGuardStep {
    match guard {
        CreatePublicationGuard::BeforeStart {
            held_under_live_custody: true,
        } => CreatePublicationGuardStep::Start,
        CreatePublicationGuard::InSnapshot {
            expected,
            observed: Some(retained),
        } if same(expected, retained) => CreatePublicationGuardStep::Stage,
        _ => CreatePublicationGuardStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateReservationWrite<E> {
    Reserved,
    ReadCustody,
    Failed(E),
}

/// Only an acknowledged reservation admits a transaction-start confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures create_reservation_write_result(write, outcome),
))]
pub fn create_reservation_write<T, E>(write: Result<Option<T>, E>) -> CreateReservationWrite<E> {
    match write {
        Ok(Some(_)) => CreateReservationWrite::Reserved,
        Ok(None) => CreateReservationWrite::ReadCustody,
        Err(error) => CreateReservationWrite::Failed(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateUnmatchedReservation {
    Withhold,
    ReadTerminal,
}

/// An unmatched write can seek terminal replay only after losing its live custody.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures create_unmatched_reservation_result(live, outcome),
))]
pub fn create_unmatched_reservation(live: bool) -> CreateUnmatchedReservation {
    if live {
        CreateUnmatchedReservation::Withhold
    } else {
        CreateUnmatchedReservation::ReadTerminal
    }
}

/// Release the owner slot using the Create that originally acquired it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_slot_release_origin_result(resource, kind, phase, operation, admitted_fence, current_fence, result),
))]
pub fn create_slot_release_origin<'a>(
    resource: &OperationResource,
    kind: MajorOpKind,
    phase: OpExecPhase,
    operation: &'a str,
    admitted_fence: u64,
    current_fence: u64,
) -> Option<(&'a str, u64)> {
    if !matches!(resource, OperationResource::Sandbox)
        || !matches!(
            kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        )
        || !matches!(phase, OpExecPhase::FencingRollback)
        || operation.is_empty()
        || admitted_fence == 0
        || admitted_fence > current_fence
    {
        return None;
    }
    Some((operation, admitted_fence))
}

/// Clock readings around one Phase C contention retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateRetryObservation {
    BeforeDelay,
    BeforeSleep { now_ms: i64, delay_ms: i64 },
    AfterSleep { now_ms: i64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateRetryStep {
    Stop,
    ReadDelay,
    Sleep,
    Retry,
}

/// A retry can start only while both the attempt budget and original deadline allow it.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures create_publication_retry_result(attempt, limit, deadline_ms, observation, step),
))]
pub fn create_publication_retry(
    attempt: usize,
    limit: usize,
    deadline_ms: i64,
    observation: CreateRetryObservation,
) -> CreateRetryStep {
    if attempt >= limit {
        return CreateRetryStep::Stop;
    }
    match observation {
        CreateRetryObservation::BeforeDelay => CreateRetryStep::ReadDelay,
        CreateRetryObservation::BeforeSleep { now_ms, delay_ms }
            if i64::MIN < deadline_ms
                && (i128::from(now_ms) + i128::from(delay_ms)) < i128::from(deadline_ms) =>
        {
            CreateRetryStep::Sleep
        }
        CreateRetryObservation::AfterSleep { now_ms } if now_ms < deadline_ms => {
            CreateRetryStep::Retry
        }
        _ => CreateRetryStep::Stop,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateReplayStart {
    Superseded,
    StaleFence,
    ReadReceipt,
}

/// Seek the terminal receipt only while the observed lease still names this fence.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures create_replay_start_result(requested, observed, step),
))]
pub fn create_replay_start(requested: i64, observed: Option<i64>) -> CreateReplayStart {
    match observed {
        None => CreateReplayStart::Superseded,
        Some(fence) if fence == requested => CreateReplayStart::ReadReceipt,
        Some(_) => CreateReplayStart::StaleFence,
    }
}

/// Immutable writer coordinates checked when the second read sees a receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreateReplayCustody<'a> {
    pub operation: &'a str,
    pub kind: MajorOpKind,
    pub owner: &'a str,
    pub fence: u64,
    pub phase: OpExecPhase,
}

/// A receipt-qualified row or the evidence retained by the initial read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateReplayRead<'a> {
    MissingLease,
    Match {
        lease: CreateReplayCustody<'a>,
        terminal_fence: Option<i64>,
    },
    Miss {
        terminal_fence: Option<i64>,
        holds_reservation: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateReplayOutcome {
    Replayed,
    Superseded,
    Withheld,
    Corrupt,
}

/// Classify the second read using the exact lease bound to the returned receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_replay_outcome_result(expected, read, result),
))]
pub fn create_replay_outcome(
    expected: CreateReplayCustody<'_>,
    read: CreateReplayRead<'_>,
) -> CreateReplayOutcome {
    match read {
        CreateReplayRead::MissingLease => CreateReplayOutcome::Corrupt,
        CreateReplayRead::Match {
            lease,
            terminal_fence,
        } => {
            if lease.operation == expected.operation
                && lease.kind as u8 == expected.kind as u8
                && lease.owner == expected.owner
                && lease.fence == expected.fence
                && lease.phase as u8 == expected.phase as u8
                && matches!(terminal_fence, Some(fence) if fence as i128 == expected.fence as i128)
            {
                CreateReplayOutcome::Replayed
            } else {
                CreateReplayOutcome::Corrupt
            }
        }
        CreateReplayRead::Miss {
            terminal_fence,
            holds_reservation,
        } => {
            if holds_reservation
                && !matches!(terminal_fence, Some(fence) if fence as i128 == expected.fence as i128)
            {
                CreateReplayOutcome::Withheld
            } else {
                CreateReplayOutcome::Superseded
            }
        }
    }
}

/// A matching durable receipt fixes the publication time for identical replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_publication_timestamp_result(proposed, observed, result),
))]
pub fn create_publication_timestamp<'a, E>(
    proposed: &'a str,
    observed: Option<Result<&'a str, E>>,
) -> Result<&'a str, E> {
    match observed {
        Some(saved) => saved,
        None => Ok(proposed),
    }
}

/// A rollback of a Prepared Create requires its original startup witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_rollback_startup_result(sandbox, parent, status, kind, startup, result),
))]
pub fn create_rollback_startup<T>(
    sandbox: &str,
    parent: &str,
    status: SandboxStatus,
    kind: MajorOpKind,
    startup: Option<T>,
) -> Option<Option<T>> {
    if sandbox != parent
        || !matches!(status, SandboxStatus::Provisioning)
        || matches!(kind, MajorOpKind::ClaimPreparedSandbox) != startup.is_some()
    {
        return None;
    }
    Some(startup)
}
