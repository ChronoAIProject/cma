//! Which retained checkpoint an audit may trust, and which refusal revokes it.

use crate::operation_claims::rules::same_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("semantic_audit_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures audit_checkpoint_position(prior, current, confirmed)))]
pub fn same_position(prior: (u64, u64), current: (u64, u64)) -> bool {
    prior.0 == current.0 && prior.1 == current.1
}

/// Where the audited Agent row comes from once the semantic fold is known.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditRow<'a, R> {
    Unneeded,
    Observed(&'a R),
    LookUp,
}

/// A valid fold needs no row. Otherwise the caller's observed row wins over a lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures audit_row_selection(fold_valid, observed, source)))]
pub fn audit_row<R>(fold_valid: bool, observed: Option<&R>) -> AuditRow<'_, R> {
    if fold_valid {
        return AuditRow::Unneeded;
    }
    match observed {
        Some(row) => AuditRow::Observed(row),
        None => AuditRow::LookUp,
    }
}

/// The checkpoint stored on the audited row, with the domain's own two verdicts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PriorCheckpoint<'a> {
    pub position: (u64, u64),
    pub history: &'a [u8],
    pub valid: bool,
    pub matches_agent: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AuditedAgent<'a> {
    pub position: (u64, u64),
    pub history: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditStep {
    Keep,
    Validate,
    Quarantine,
}

/// Only a trusted prior is validated again, and only its refusal revokes the row.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures
    audit_checkpoint_step(fold_valid, prior, current, retained_valid, step),
))]
pub fn audit_step(
    fold_valid: bool,
    prior: Option<PriorCheckpoint<'_>>,
    current: AuditedAgent<'_>,
    retained_valid: Option<bool>,
) -> AuditStep {
    let Some(prior) = prior else {
        return AuditStep::Keep;
    };
    let same_checkpoint = same_position(prior.position, current.position)
        && same_bytes(prior.history, current.history)
        && prior.valid
        && prior.matches_agent;
    if fold_valid || !same_checkpoint {
        return AuditStep::Keep;
    }
    match retained_valid {
        None => AuditStep::Validate,
        Some(true) => AuditStep::Keep,
        Some(false) => AuditStep::Quarantine,
    }
}
