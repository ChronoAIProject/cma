//! Ledger read, admission and debit plans over decoded values.

use super::{generation_flag, settlement_debit, DocumentError, DocumentSourceReservation};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongo_quota_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaRead {
    Disabled,
    ReadActivation,
    NotReady,
    ReadOwner,
}

/// Rule — A disabled read touches no ledger, and a ready activation is required to read usage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_read_result(enabled, activation, result)))]
pub fn quota_read(enabled: bool, activation: Option<bool>) -> QuotaRead {
    if !enabled {
        QuotaRead::Disabled
    } else {
        match activation {
            None => QuotaRead::ReadActivation,
            Some(false) => QuotaRead::NotReady,
            Some(true) => QuotaRead::ReadOwner,
        }
    }
}

/// Rule — Only a missing owner is treated as zero usage. Corrupt retained counters remain an error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_observed_usage_result(owner, result)))]
pub fn quota_observed_usage(
    owner: Option<Result<[u64; 3], DocumentError>>,
) -> Result<[u64; 3], DocumentError> {
    match owner {
        Some(usage) => usage,
        None => Ok([0, 0, 0]),
    }
}

/// Rule — Configured generation writes take precedence over the persisted flag.
/// An existing namespace alone also requires checking its binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_bound_generation_result(configured, namespace, present, stored, result)))]
pub fn quota_bound_generation(
    configured: bool,
    namespace: bool,
    present: bool,
    stored: Option<bool>,
) -> Result<(bool, bool), DocumentError> {
    let generation = configured || generation_flag(present, stored)?;
    Ok((generation, generation || namespace))
}

/// Rule — Source quota reservation has 32 transaction attempts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_attempt_budget_result(result)))]
pub fn quota_attempt_budget() -> u64 {
    32
}

/// Rule — Use the one-based attempt in milliseconds, saturating at 16.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_retry_delay_result(attempt, result)))]
pub fn quota_retry_delay(attempt: u64) -> u64 {
    if attempt >= 15 {
        16
    } else {
        attempt + 1
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerAdmission<'a> {
    pub owner: &'a str,
    pub document: &'a str,
    pub digest: &'a str,
    pub fence_increment: i64,
    pub initial_usage: [i64; 3],
    pub schema: i64,
}

/// Rule — Admission uses one source identity and increments its owner's fence once.
/// A new owner starts with zero counters at ledger schema 1.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_admission_result(source, result)))]
pub fn owner_admission(source: &DocumentSourceReservation) -> OwnerAdmission<'_> {
    OwnerAdmission {
        owner: source.owner_hash.as_str(),
        document: source.document_id.as_str(),
        digest: source.sha256.as_str(),
        fence_increment: 1,
        initial_usage: [0, 0, 0],
        schema: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChargeRange<'a> {
    pub owner: &'a str,
    pub document: &'a str,
    pub kind: &'static str,
    pub end_suffix: &'static str,
    pub start_operator: &'static str,
    pub end_operator: &'static str,
}

/// Rule — Charge discovery stays within the exact owner's document and lowercase digest range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures charge_range_result(source, result)))]
pub fn charge_range(source: &DocumentSourceReservation) -> ChargeRange<'_> {
    ChargeRange {
        owner: source.owner_hash.as_str(),
        document: source.document_id.as_str(),
        kind: "object",
        end_suffix: "g",
        start_operator: "$gte",
        end_operator: "$lt",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicationSlot<'a> {
    pub owner: &'a str,
    pub document: &'a str,
    pub kind: &'static str,
    pub schema: i64,
}

/// Rule — A publication slot belongs to the exact owner and document under the stored slot schema and kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_slot_result(source, result)))]
pub fn publication_slot(source: &DocumentSourceReservation) -> PublicationSlot<'_> {
    PublicationSlot {
        owner: source.owner_hash.as_str(),
        document: source.document_id.as_str(),
        kind: "document_publication",
        schema: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettlementOwner<'a> {
    pub owner: &'a str,
    pub documents: i64,
    pub bytes: i64,
    pub objects: i64,
    pub changes: [i64; 3],
    pub delete_document: bool,
    pub sufficient_operator: &'static str,
}

/// Rule — Only one removed source permits settlement. Debit the exact bytes and
/// require sufficient counters on the source owner. Release a document only if its
/// last object is gone, there is no active row and the slot permits release.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires source.bytes <= i64::MAX as u64, ensures settlement_owner_result(source, removed, active, other, slot, result)))]
pub fn settlement_owner(
    source: &DocumentSourceReservation,
    removed: u64,
    active: bool,
    other: bool,
    slot: bool,
) -> Result<SettlementOwner<'_>, DocumentError> {
    let debit = settlement_debit(source, removed, active, other, slot)?;
    let documents = debit[0];
    let bytes = debit[1];
    let objects = debit[2];
    Ok(SettlementOwner {
        owner: source.owner_hash.as_str(),
        documents,
        bytes,
        objects,
        changes: [-documents, -bytes, -objects],
        delete_document: documents == 1,
        sufficient_operator: "$gte",
    })
}

/// Rule — Delay each grant retry by 10, 20, 40 or 80 ms plus the low nibble of the rotated seed.
/// The initial attempt has no delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_retry_delay_result(attempt, seed, result)))]
pub fn grant_retry_delay(attempt: u32, seed: u64) -> Option<u64> {
    let (base, raised, upper_divisor) = match attempt {
        1 => (10, (seed % 8) * 2, 9_223_372_036_854_775_808u64),
        2 => (20, (seed % 4) * 4, 4_611_686_018_427_387_904u64),
        3 => (40, (seed % 2) * 8, 2_305_843_009_213_693_952u64),
        4 => (80, 0, 1_152_921_504_606_846_976u64),
        _ => return None,
    };
    let wrapped = seed / upper_divisor;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(upper_divisor == grant_retry_divisor(attempt));
        assert(raised as int == (seed as int % (16int / grant_retry_scale(attempt))) * grant_retry_scale(attempt));
        assert(0 <= wrapped < 16);
    }
    Some(base + raised + wrapped)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaAttemptError {
    BodyDriver { retryable: bool },
    BodyDomain(DocumentError),
    Commit { retryable: bool, unknown: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaAttemptAction {
    AbortAndRetry,
    AbortAndReturn(DocumentError),
    Return(DocumentError),
}

/// Rule — Retry a transient body failure or a retryable or uncertain quota commit
/// after aborting. Preserve body refusals and stop on other commit errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_attempt_action_result(error, result)))]
pub fn quota_attempt_action(error: QuotaAttemptError) -> QuotaAttemptAction {
    match error {
        QuotaAttemptError::BodyDomain(error) => QuotaAttemptAction::AbortAndReturn(error),
        QuotaAttemptError::BodyDriver { retryable } => {
            if retryable {
                QuotaAttemptAction::AbortAndRetry
            } else {
                QuotaAttemptAction::AbortAndReturn(DocumentError::Unavailable)
            }
        }
        QuotaAttemptError::Commit { retryable, unknown } => {
            if super::retry_commit(retryable, unknown) {
                QuotaAttemptAction::AbortAndRetry
            } else {
                QuotaAttemptAction::Return(DocumentError::Unavailable)
            }
        }
    }
}
