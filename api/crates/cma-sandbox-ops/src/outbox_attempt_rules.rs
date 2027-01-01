//! Decide who may take over a claim, under which revision, and how an attempt on a debt ends.

use crate::outbox_rules::AttemptError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_attempt_rules_spec.rs");

/// Rule — Only a named holder other than the claiming member is asked whether its process has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures holder_to_ask_rule(stored, member, result)))]
pub fn holder_to_ask<'a>(stored: Option<&'a str>, member: &str) -> Option<&'a str> {
    match stored {
        Some(holder) if !holder.is_empty() && holder != member => Some(holder),
        _ => None,
    }
}

/// Rule — The first claim has the revision one, and each further claim counts one on. After the last number there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_debt_revision_rule(last, result)))]
pub fn next_debt_revision(last: Option<i64>) -> Option<i64> {
    match last {
        None => Some(1),
        Some(last) if last == i64::MAX => None,
        Some(last) => Some(last + 1),
    }
}

/// Rule — A claimed debt keeps the refusal of its discovery. Without one it has the refusal of the claimed row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_refusal_rule(discovered, claimed, result)))]
pub fn claim_refusal(
    discovered: Option<AttemptError>,
    claimed: Option<AttemptError>,
) -> Option<AttemptError> {
    match discovered {
        Some(error) => Some(error),
        None => claimed,
    }
}

// Rule — A claim records damaged metadata only when its discovery refused the envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(invalid => ensures discovered_invalid_metadata_rule(discovered, invalid)))]
pub fn discovered_invalid_metadata(discovered: Option<AttemptError>) -> bool {
    matches!(discovered, Some(AttemptError::InvalidEnvelope))
}

/// Whether the result of an attempt may be written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptAdmission {
    Admitted,
    RefusedDebt,
    Exhausted,
}

/// Rule — A refused debt ends only as a dead letter with its own refusal, which is asked first. An exhausted count ends only as a dead letter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_admission_rule(refused, dead_letter, attempts, result)))]
pub fn attempt_admission(
    refused: Option<AttemptError>,
    dead_letter: Option<AttemptError>,
    attempts: Option<i64>,
) -> AttemptAdmission {
    match (refused, dead_letter) {
        (Some(refusal), Some(error)) if refusal as u8 == error as u8 => {}
        (Some(_), _) => return AttemptAdmission::RefusedDebt,
        (None, _) => {}
    }
    if matches!(attempts, Some(count) if count == i64::MAX) && dead_letter.is_none() {
        AttemptAdmission::Exhausted
    } else {
        AttemptAdmission::Admitted
    }
}

/// What an attempt reports.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptReport {
    /// A settlement without evidence of a released Home.
    Settled,
    /// A settlement with the evidence of a released Home.
    HomeSettled,
    Readmitted,
    Held {
        error: AttemptError,
    },
    Repeated {
        next_at_ms: i64,
    },
    DeadLetter,
}

/// How the debt goes on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptEnd {
    Settled,
    Pending,
    DeadLetter,
    Exhausted,
    NeedsEvidence,
    HoldReason,
    RetryTime,
}

/// Rule — A debt that needs evidence is not settled without it. A hold names the missing authorization. A repeat needs a further revision and count, which is asked first, and a later time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_end_rule(report, unobserved_migration, has_home, revision, attempts, now_ms, result)))]
pub fn attempt_end(
    report: AttemptReport,
    unobserved_migration: bool,
    has_home: bool,
    revision: i64,
    attempts: i64,
    now_ms: i64,
) -> AttemptEnd {
    match report {
        AttemptReport::Settled if unobserved_migration || has_home => AttemptEnd::NeedsEvidence,
        AttemptReport::Settled | AttemptReport::HomeSettled => AttemptEnd::Settled,
        AttemptReport::Readmitted => AttemptEnd::Pending,
        AttemptReport::Held { error } => {
            if matches!(error, AttemptError::ReauthorizationRequired) {
                AttemptEnd::Pending
            } else {
                AttemptEnd::HoldReason
            }
        }
        AttemptReport::Repeated { .. } if revision == i64::MAX || attempts == i64::MAX - 1 => {
            AttemptEnd::Exhausted
        }
        AttemptReport::Repeated { next_at_ms } if next_at_ms <= now_ms => AttemptEnd::RetryTime,
        AttemptReport::Repeated { .. } => AttemptEnd::Pending,
        AttemptReport::DeadLetter => AttemptEnd::DeadLetter,
    }
}

/// Rule — Each written attempt counts one, until the count has reached the last number.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_step_rule(attempts, result)))]
pub fn attempt_step(attempts: i64) -> i64 {
    if attempts < i64::MAX {
        1
    } else {
        0
    }
}
