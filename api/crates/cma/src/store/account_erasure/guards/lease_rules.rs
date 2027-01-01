//! Interpret the retained retirement and work leases before an erasure can proceed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservedOperation<L> {
    Retirement(L),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementEvidence {
    pub seal: bool,
    pub debt_groups: bool,
    pub no_effect_proofs: bool,
    pub preemption: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures erasure_retirement_lease_rule(operation, retired, evidence, result),
))]
pub fn retirement_lease_disposition<L>(
    operation: Option<ObservedOperation<L>>,
    retired: bool,
    evidence: RetirementEvidence,
) -> Result<Option<L>, ()> {
    match operation {
        Some(ObservedOperation::Retirement(lease)) => Ok(Some(lease)),
        Some(ObservedOperation::Other) if retired => Err(()),
        _ if evidence.seal
            || evidence.debt_groups
            || evidence.no_effect_proofs
            || evidence.preemption =>
        {
            Err(())
        }
        _ => Ok(None),
    }
}

/// Distinguish an absent lease from a present lease with an unreadable expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(blocks =>
    ensures erasure_retired_work_rule(retired, expiry, now, blocks),
))]
pub fn retired_work_blocks(retired: bool, expiry: Option<Option<i64>>, now: Option<i64>) -> bool {
    if !retired {
        return true;
    }
    match (expiry, now) {
        (None, _) => false,
        (Some(Some(expiry)), Some(now)) => expiry > now,
        _ => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(revision =>
    ensures erasure_retirement_parent_revision_rule(stored, expected, revision),
))]
pub fn retirement_parent_revision<T>(stored: Option<T>, expected: u64) -> Option<(T, i64)> {
    match stored {
        Some(value) if expected <= i64::MAX as u64 => Some((value, expected as i64)),
        _ => None,
    }
}
