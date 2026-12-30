//! Work and lease fields in an account deletion receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErasureLease {
    pub holder: String,
    pub fence: u64,
    pub token: String,
    pub expires_at: String,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErasureWork {
    pub ready_at: String,
    pub attempts: u32,
    pub next_fence: u64,
    pub lease: Option<ErasureLease>,
}
/// Add a duration to a decoded receipt clock value without wraparound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shifted_receipt_time_rule(observed, duration, result)))]
pub fn shift_receipt_time(observed: Option<u64>, duration: u64) -> Option<u64> {
    match observed {
        Some(seconds) => seconds.checked_add(duration),
        None => None,
    }
}

/// Only a nonempty holder and a positive lease for due work can reach claim preparation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_input_rule(holder_present, positive_lease, due, result)))]
pub fn claim_inputs_admitted(holder_present: bool, positive_lease: bool, due: bool) -> bool {
    holder_present && positive_lease && due
}

/// A due claim consumes the current fence and reserves the next value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_claim_fence_rule(current, result)))]
pub fn next_claim_fence(current: u64) -> Option<u64> {
    current.checked_add(1)
}

/// A release may reset, defer, reschedule a retry, or preserve the current schedule.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LeaseRelease {
    Reset { at: String },
    Defer { until: String },
    Retry { until: String, attempts: u32 },
    KeepSchedule,
}

#[cfg_attr(verus_keep_ghost, verus_spec(ensures release_lease_rule(*old(work), release, *final(work))))]
pub fn release_lease(work: &mut ErasureWork, release: LeaseRelease) {
    match release {
        LeaseRelease::Reset { at } => {
            work.ready_at = at;
            work.attempts = 0;
        }
        LeaseRelease::Defer { until } => work.ready_at = until,
        LeaseRelease::Retry { until, attempts } => {
            work.ready_at = until;
            work.attempts = attempts;
        }
        LeaseRelease::KeepSchedule => {}
    }
    work.lease = None;
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renew_lease_rule(*old(work), expiry, *final(work), result)))]
pub fn renew_lease(work: &mut ErasureWork, expiry: String) -> bool {
    if let Some(lease) = &mut work.lease {
        lease.expires_at = expiry;
        true
    } else {
        false
    }
}

/// Install exactly the claim reserved by the preceding counter checks.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures install_lease_rule(*old(work), lease, successor, *final(work))))]
pub fn install_lease(work: &mut ErasureWork, lease: ErasureLease, successor: u64) {
    work.next_fence = successor;
    work.lease = Some(lease);
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_work_rule(at, result)))]
pub fn first_work(at: &str) -> ErasureWork {
    ErasureWork {
        ready_at: at.to_owned(),
        attempts: 0,
        next_fence: 1,
        lease: None,
    }
}

/// The requested receipt's deadline is one week after the supplied decoded request time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_deadline_rule(requested, result)))]
pub fn initial_request_deadline(requested: Option<u64>) -> Option<u64> {
    shift_receipt_time(requested, 7 * 86_400)
}

/// Completed steps are appended once so the full earlier history remains in its original order.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures completed_history_rule(old(history)@, progress, final(history)@)))]
pub fn append_completed_step<P>(history: &mut Vec<P>, progress: P) {
    history.push(progress);
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountDeletionStatus {
    Running,
    Blocked,
    Completed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ErasureFenceAdmission {
    Live,
    InvalidTime,
    Stale,
}

/// Reject a stale lease before clock validation can authorize a transition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_fence_admission_rule(fence_live, time_valid, result)))]
pub fn account_erasure_fence_admission(
    fence_live: bool,
    time_valid: bool,
) -> ErasureFenceAdmission {
    if !fence_live {
        ErasureFenceAdmission::Stale
    } else if !time_valid {
        ErasureFenceAdmission::InvalidTime
    } else {
        ErasureFenceAdmission::Live
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_active_status_rule(status, result)))]
pub fn account_erasure_status_active(status: AccountDeletionStatus) -> bool {
    matches!(
        status,
        AccountDeletionStatus::Running | AccountDeletionStatus::Blocked
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_rearm_admission_rule(status, result)))]
pub fn account_erasure_can_rearm(status: AccountDeletionStatus) -> bool {
    matches!(status, AccountDeletionStatus::Blocked)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ErasureStatusWrite<B> {
    Block(B),
    Rearm,
}

/// Apply the status and reason together after the audit event has been admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures erasure_status_write_rule(write, *final(status), *final(block))))]
pub fn apply_erasure_status_write<B>(
    status: &mut AccountDeletionStatus,
    block: &mut Option<B>,
    write: ErasureStatusWrite<B>,
) {
    match write {
        ErasureStatusWrite::Block(reason) => {
            *status = AccountDeletionStatus::Blocked;
            *block = Some(reason);
        }
        ErasureStatusWrite::Rearm => {
            *status = AccountDeletionStatus::Running;
            *block = None;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasureStep {
    Inventory,
    RetireSandboxes,
    ReleaseHomes,
    EraseRecords,
    EraseObjects,
    RevokeCredentials,
    VerifyNoResidue,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ERASURE_ORDER: [ErasureStep; 7] = [
    ErasureStep::Inventory,
    ErasureStep::RetireSandboxes,
    ErasureStep::ReleaseHomes,
    ErasureStep::EraseRecords,
    ErasureStep::EraseObjects,
    ErasureStep::RevokeCredentials,
    ErasureStep::VerifyNoResidue,
];

/// Bind a persisted step to its position in the fixed erasure lifecycle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures erasure_position_rule(step, result)))]
pub fn erasure_step_position(step: ErasureStep) -> usize {
    match step {
        ErasureStep::Inventory => 0,
        ErasureStep::RetireSandboxes => 1,
        ErasureStep::ReleaseHomes => 2,
        ErasureStep::EraseRecords => 3,
        ErasureStep::EraseObjects => 4,
        ErasureStep::RevokeCredentials => 5,
        ErasureStep::VerifyNoResidue => 6,
    }
}

/// A new receipt requires the actual requester's personal identifier and a valid receipt ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_receipt_identity_rule(subject_present, receipt_id_valid, result)))]
pub fn new_receipt_identity_allowed(subject_present: bool, receipt_id_valid: bool) -> bool {
    subject_present && receipt_id_valid
}

/// Starting state for an admitted erasure receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialErasureState {
    pub status: AccountDeletionStatus,
    pub step: ErasureStep,
    pub work: ErasureWork,
    pub revision: u64,
    pub event_seq: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_erasure_state_rule(requested_at, result)))]
pub fn initial_erasure_state(requested_at: &str) -> InitialErasureState {
    InitialErasureState {
        status: AccountDeletionStatus::Running,
        step: ErasureStep::Inventory,
        work: first_work(requested_at),
        revision: 1,
        event_seq: 1,
    }
}
