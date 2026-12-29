//! Decisions shared by MongoDB migration ledgers after reading stored evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("migration_ledger_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptField {
    Missing,
    Malformed,
    Present,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimObservation {
    AbortBarrier { unsettled: bool },
    Manifest { complete: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimRefusal {
    Unsettled,
    Completed,
}

// Rule — Select the first catalog entry with the complete supplied migration identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures migration_index_rule(ids@, supplied, result),
))]
pub fn migration_index(ids: &[&str], supplied: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= ids.len(),
            forall |at: int| 0 <= at < index ==> (#[trigger] ids@[at])@ != supplied@,
        decreases ids.len() - index,
    ))]
    while index < ids.len() {
        if ids[index] == supplied {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — A complete manifest needs its stored receipt before the application reports completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completion_confirmed_rule(manifest_complete, receipt_found, result),
))]
pub fn completion_confirmed(
    manifest_complete: bool,
    receipt_found: bool,
) -> Result<bool, &'static str> {
    if !manifest_complete {
        Ok(false)
    } else if receipt_found {
        Ok(true)
    } else {
        Err("completion receipt missing")
    }
}

// Rule — Refuse an unsettled barrier and a completed manifest at their respective claim stages.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures claim_allowed_rule(observation, result),
))]
pub fn claim_allowed(observation: ClaimObservation) -> Result<(), ClaimRefusal> {
    match observation {
        ClaimObservation::AbortBarrier { unsettled: true } => Err(ClaimRefusal::Unsettled),
        ClaimObservation::Manifest { complete: true } => Err(ClaimRefusal::Completed),
        _ => Ok(()),
    }
}

// Rule — Reject identity drift before malformed completion and require a receipt field exactly for a completed manifest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures manifest_valid_rule(header_matches, completed, receipt, result),
))]
pub fn validate_manifest(
    header_matches: bool,
    completed: Option<bool>,
    receipt: ReceiptField,
) -> Result<bool, &'static str> {
    if !header_matches {
        return Err("migration manifest checksum or shape drift");
    }
    let completed = completed.ok_or("migration completion malformed")?;
    if (completed && !matches!(receipt, ReceiptField::Present))
        || (!completed && !matches!(receipt, ReceiptField::Missing))
    {
        return Err("migration completion receipt missing or premature");
    }
    Ok(completed)
}

// Rule — A resumed writer has exactly the successor of the previously observed fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures exact_fence_successor_rule(previous, current, result),
))]
pub fn exact_fence_successor(previous: i64, current: i64) -> bool {
    previous.checked_add(1) == Some(current)
}

// Rule — A commit with an unknown acknowledgment is confirmed only by matching readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures commit_reconciliation_rule(receipt_matches, unresolved, result),
))]
pub fn reconcile_commit<E>(receipt_matches: bool, unresolved: E) -> Result<(), E> {
    if receipt_matches {
        Ok(())
    } else {
        Err(unresolved)
    }
}
