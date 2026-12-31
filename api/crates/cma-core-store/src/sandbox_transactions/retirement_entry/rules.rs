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
