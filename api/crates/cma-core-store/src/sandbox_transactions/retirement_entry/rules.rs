//! Pure decisions of the retirement entry.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementSource {
    Owner,
    Operator,
    Conflict,
}

/// Rule — An operator retires only the Sandbox and the owner of its own snapshot. Without a snapshot the retirement is the owner's.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures retirement_source_rule(snapshot, owner, sandbox, source)))]
pub fn retirement_source(
    snapshot: Option<(&str, &str)>,
    owner: &str,
    sandbox: &str,
) -> RetirementSource {
    match snapshot {
        None => RetirementSource::Owner,
        Some((snapshot_owner, snapshot_sandbox)) => {
            if snapshot_owner == owner && snapshot_sandbox == sandbox {
                RetirementSource::Operator
            } else {
                RetirementSource::Conflict
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SealKind {
    Sealed,
    Replayed,
    Retired,
}

/// Rule — A new or repeated seal wakes the cleanup. A Sandbox that is already retired has none left.
#[cfg_attr(verus_keep_ghost, verus_spec(wakes => ensures wakes_cleanup_rule(kind, wakes)))]
pub fn wakes_cleanup(kind: SealKind) -> bool {
    !matches!(kind, SealKind::Retired)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementAccount {
    Open,
    Erasing,
    Unreadable,
}

/// Rule — Only an account that was read and is not being erased is open.
#[cfg_attr(verus_keep_ghost, verus_spec(account => ensures retirement_account_rule(erasing, account)))]
pub fn retirement_account(erasing: Option<bool>) -> RetirementAccount {
    match erasing {
        Some(false) => RetirementAccount::Open,
        Some(true) => RetirementAccount::Erasing,
        None => RetirementAccount::Unreadable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimConfirmation {
    Keep,
    Read,
    Unconfirmed,
}

/// Rule — After an unknown commit, a result that wrote a claim is kept only when that claim is stored. A result that wrote nothing is kept without a read.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmation => ensures claim_confirmation_rule(committed, stored, confirmation)))]
pub fn claim_confirmation(committed: bool, stored: Option<bool>) -> ClaimConfirmation {
    if !committed {
        return ClaimConfirmation::Keep;
    }
    match stored {
        None => ClaimConfirmation::Read,
        Some(true) => ClaimConfirmation::Keep,
        Some(false) => ClaimConfirmation::Unconfirmed,
    }
}

/// Rule — An ordinary retirement starts only with a valid time and a manager. An invalid time is reported first, and a missing manager has its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures ordinary_admission_rule(time, manager, no_manager, admission)))]
pub fn ordinary_admission<E>(
    time: Result<i64, E>,
    manager: Option<&str>,
    no_manager: E,
) -> Result<(i64, &str), E> {
    let now_ms = match time {
        Ok(now_ms) => now_ms,
        Err(invalid) => return Err(invalid),
    };
    match manager {
        Some(member) => Ok((now_ms, member)),
        None => Err(no_manager),
    }
}

/// Rule — A retirement with a claim starts only with a valid time and a manager. An invalid time is reported first, and only a valid request without a manager is left to the ordinary path.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures claimed_admission_rule(time, manager, admission)))]
pub fn claimed_admission<O, B, E>(
    time: Result<i64, E>,
    manager: Option<&str>,
) -> Result<(i64, &str), ClaimedEnd<O, B, E>> {
    let now_ms = match time {
        Ok(now_ms) => now_ms,
        Err(invalid) => return Err(ClaimedEnd::InvalidTime(invalid)),
    };
    match manager {
        Some(member) => Ok((now_ms, member)),
        None => Err(ClaimedEnd::NoManager),
    }
}

/// The store errors that matter after the attempts, with the text of a refused transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptError {
    AccountDeletion,
    NotFound,
    Conflict,
    LifecycleBusy,
    InvalidTransaction(&'static str),
    Other,
}

/// Rule — A missing Sandbox, a conflict, a busy lifecycle and exactly the refused transition to retirement leave the answer to the ordinary path. An account that is being erased and every other failure keep their own error.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures failed_attempts_rule(observed, error, end)))]
pub fn failed_attempts<O, B, E>(observed: AttemptError, error: E) -> ClaimedEnd<O, B, E> {
    let refused = match observed {
        AttemptError::AccountDeletion => return ClaimedEnd::Erasing(error),
        AttemptError::NotFound | AttemptError::Conflict | AttemptError::LifecycleBusy => true,
        AttemptError::InvalidTransaction(text) => text == "sandbox cannot transition to retirement",
        AttemptError::Other => false,
    };
    if refused {
        ClaimedEnd::Refused
    } else {
        ClaimedEnd::Failed(error)
    }
}

/// How a retirement with a claim ended, before or after its attempts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimedEnd<O, B, E> {
    InvalidTime(E),
    NoManager,
    Committed {
        outcome: O,
        encoded: B,
    },
    Replayed(B),
    FingerprintMismatch,
    Fallback,
    /// The seal itself found that the account is being erased.
    Erasing(E),
    /// The Sandbox did not allow this seal now.
    Refused,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimedAnswer<B, E> {
    Completed(B),
    FingerprintMismatch,
    Fallback,
    Error(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ClaimedStep<O, B, E> {
    pub check_account: bool,
    pub committed: Option<O>,
    pub answer: ClaimedAnswer<B, E>,
}

/// Rule — A committed retirement answers at once and wakes the cleanup. A seal that found the account being erased also answers at once. Every other end checks the account first. A refused seal and a missing manager use the ordinary path, and a failure keeps its error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures claimed_retirement_rule(end, step)))]
pub fn claimed_retirement<O, B, E>(end: ClaimedEnd<O, B, E>) -> ClaimedStep<O, B, E> {
    let (check_account, committed, answer) = match end {
        ClaimedEnd::Committed { outcome, encoded } => {
            (false, Some(outcome), ClaimedAnswer::Completed(encoded))
        }
        ClaimedEnd::Erasing(error) => (false, None, ClaimedAnswer::Error(error)),
        ClaimedEnd::Replayed(encoded) => (true, None, ClaimedAnswer::Completed(encoded)),
        ClaimedEnd::FingerprintMismatch => (true, None, ClaimedAnswer::FingerprintMismatch),
        ClaimedEnd::NoManager => (true, None, ClaimedAnswer::Fallback),
        ClaimedEnd::Fallback => (true, None, ClaimedAnswer::Fallback),
        ClaimedEnd::Refused => (true, None, ClaimedAnswer::Fallback),
        ClaimedEnd::InvalidTime(error) => (true, None, ClaimedAnswer::Error(error)),
        ClaimedEnd::Failed(error) => (true, None, ClaimedAnswer::Error(error)),
    };
    ClaimedStep {
        check_account,
        committed,
        answer,
    }
}
