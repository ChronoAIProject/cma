//! The fence, admission and settlement of one keyed append.
use crate::agent_log_storage::publication_admission::rules::AdmissionKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ATTEMPT_FIELD: &str = "keyed_publication_attempt_v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ATTEMPT_FENCE: &str = "keyed_publication_fence";

/// A new attempt waits until the earlier one is settled.
#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures keyed_attempt_clear_rule(pending, clear)))]
pub fn attempt_clear<T>(pending: Option<&T>) -> bool {
    pending.is_none()
}

/// The stored fence by its own type. Another type is not a fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredFence {
    Absent,
    Int64(i64),
    Other,
}

/// Fences start at one and only grow.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures keyed_attempt_fence_rule(stored, next)))]
pub fn next_fence(stored: StoredFence) -> Option<i64> {
    match stored {
        StoredFence::Absent => Some(1),
        StoredFence::Int64(value) if value > 0 => value.checked_add(1),
        _ => None,
    }
}

/// A legacy log is activated first. A segmented one is admitted only for a rollover.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures keyed_admission_kind_rule(rollover, kind)))]
pub fn admission_kind(rollover: Option<bool>) -> Option<AdmissionKind> {
    match rollover {
        None => Some(AdmissionKind::Activation),
        Some(true) => Some(AdmissionKind::Rollover),
        Some(false) => None,
    }
}

/// Only the first publication of a legacy log needs its source-key index checked now.
#[cfg_attr(verus_keep_ghost, verus_spec(checks => ensures keyed_index_check_rule(kind, checks)))]
pub fn checks_index(kind: AdmissionKind) -> bool {
    matches!(kind, AdmissionKind::Activation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreparedSource<P> {
    /// Stage the legacy source under this permit.
    Stage(P),
    Segmented,
    Refused,
}

/// A rollover has no permit to stage. Every other admission without a permit is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures keyed_prepared_source_rule(kind, permit, source)))]
pub fn prepared_source<P>(kind: AdmissionKind, permit: Option<P>) -> PreparedSource<P> {
    match permit {
        Some(permit) => PreparedSource::Stage(permit),
        None => match kind {
            AdmissionKind::Rollover => PreparedSource::Segmented,
            _ => PreparedSource::Refused,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settlement {
    Settled,
    Changed,
    Unresolved,
}

/// Only the attempted publication itself settles an unknown commit.
#[cfg_attr(verus_keep_ghost, verus_spec(settled =>
    requires forall |left: &'a P, right: &'a P| #[trigger] equal.requires((left, right)),
        recorded matches Some(recorded) ==> crate::rules::single_answer(equal, (recorded, attempted)),
    ensures keyed_settlement_rule(recorded, attempted, equal, settled),
))]
pub fn settle<'a, P, F: Fn(&'a P, &'a P) -> bool>(
    recorded: Option<&'a P>,
    attempted: &'a P,
    equal: F,
) -> Settlement {
    match recorded {
        None => Settlement::Unresolved,
        Some(recorded) => {
            if equal(recorded, attempted) {
                Settlement::Settled
            } else {
                Settlement::Changed
            }
        }
    }
}
