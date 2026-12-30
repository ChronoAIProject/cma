//! Ledger read, admission and debit plans over decoded values.

use super::{generation_flag, DocumentError, DocumentSourceReservation};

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuotaAttemptBudget {
    pub attempts: u64,
    pub exhausted: DocumentError,
}

/// Rule — Source quota reservation has 32 transaction attempts before Unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_attempt_budget_result(result)))]
pub fn quota_attempt_budget() -> QuotaAttemptBudget {
    QuotaAttemptBudget {
        attempts: 32,
        exhausted: DocumentError::Unavailable,
    }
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenerationProbe {
    Read,
    Skip,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenerationObservation {
    Read(Result<bool, DocumentError>),
    Skipped,
}

/// Rule — Read the persisted generation flag exactly when generation writes are enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generation_probe_result(enabled, result)))]
pub fn generation_probe(enabled: bool) -> GenerationProbe {
    if enabled {
        GenerationProbe::Read
    } else {
        GenerationProbe::Skip
    }
}

/// Rule — An enabled reservation must observe the flag. Preserve a malformed flag refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_generation_write_result(enabled, observation, result)))]
pub fn reservation_generation_write(
    enabled: bool,
    observation: GenerationObservation,
) -> Result<bool, DocumentError> {
    match observation {
        GenerationObservation::Read(stored) if enabled => super::enable_generations(enabled, stored),
        GenerationObservation::Skipped if !enabled => Ok(false),
        _ => Err(DocumentError::Corrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentChargeProbe {
    Read,
    Skip,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentChargeObservation {
    Read(Option<bool>),
    Skipped,
}

/// Rule — A document charge needs a read only if the object has no retained charge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_charge_probe_result(object, result)))]
pub fn document_charge_probe(object: Option<bool>) -> DocumentChargeProbe {
    if object.is_none() {
        DocumentChargeProbe::Read
    } else {
        DocumentChargeProbe::Skip
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct QuotaBindingPlan<'a> {
    pub generation_writes: bool,
    pub namespace: Option<&'a str>,
}

/// Rule — Return a binding read only when configured generations, the stored generations
/// flag or an installed namespace require it. A required namespace must have a configured name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_binding_plan_result(configured, installed, flag_present, stored, namespace, result)))]
pub fn quota_binding_plan(
    configured: bool,
    installed: bool,
    flag_present: bool,
    stored: Option<bool>,
    namespace: Option<&str>,
) -> Result<QuotaBindingPlan<'_>, DocumentError> {
    let (generation_writes, bind) = quota_bound_generation(configured, installed, flag_present, stored)?;
    let namespace = if bind {
        Some(namespace.ok_or(DocumentError::Unavailable)?)
    } else {
        None
    };
    Ok(QuotaBindingPlan { generation_writes, namespace })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReserveSource {
    pub already_charged: bool,
    pub generations: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReservationWrite {
    Existing(ReserveSource),
    New {
        insert_document: bool,
        open_slot: bool,
        debit: [u64; 3],
        reserve: ReserveSource,
    },
}

/// Rule — A retained charge proceeds straight to authority reservation. A new
/// charge carries its exact ordered inserts, debit and final authority request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_write_result(deleted, object, document, usage, limits, source, generations, result)))]
pub fn reservation_write(
    deleted: bool,
    object: Option<bool>,
    document: DocumentChargeObservation,
    usage: [u64; 3],
    limits: [u64; 3],
    source: &DocumentSourceReservation,
    generations: bool,
) -> Result<ReservationWrite, DocumentError> {
    use super::ChargeEffect;
    super::permit_charge(deleted)?;
    let document = match (object, document) {
        (None, DocumentChargeObservation::Read(charge)) => charge,
        (Some(_), DocumentChargeObservation::Skipped) => None,
        _ => return Err(DocumentError::Corrupt),
    };
    let effects = super::charge_selection(deleted, object, document, usage, limits, source, generations)?;
    let Some(effects) = effects else {
        return Ok(ReservationWrite::Existing(ReserveSource { already_charged: true, generations }));
    };
    let (ChargeEffect::ChargeOwner { documents, bytes, objects }, ChargeEffect::ReserveAuthority { generations }) =
        (effects[3], effects[4])
    else {
        return Err(DocumentError::Corrupt);
    };
    Ok(ReservationWrite::New {
        insert_document: matches!(effects[0], ChargeEffect::InsertDocument),
        open_slot: matches!(effects[1], ChargeEffect::OpenSlot),
        debit: [documents, bytes, objects],
        reserve: ReserveSource { already_charged: false, generations },
    })
}
