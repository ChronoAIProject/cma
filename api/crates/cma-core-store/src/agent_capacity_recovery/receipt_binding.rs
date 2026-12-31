//! Qualify the admission and latest publication attached to a recovery carrier.

use super::{current_result::ResultPosition, result_rules::RecoveryPublication};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_binding_spec.rs");

/// The latest position belongs to the original incarnation and exact recovery step.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_source_rule(incarnation, publication_key, expected_incarnation, expected_key, result)))]
pub fn recovery_receipt_source_matches(
    incarnation: &str,
    publication_key: &str,
    expected_incarnation: &str,
    expected_key: &str,
) -> bool {
    incarnation == expected_incarnation && publication_key == expected_key
}

/// Admission records the unchanged failure sequence and one new Agent revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_lineage_rule(admitted, latest, failure_seq, retained, current, result)))]
pub fn recovery_receipt_lineage_matches(
    admitted: RecoveryPublication<'_>,
    latest: RecoveryPublication<'_>,
    failure_seq: u64,
    retained: ResultPosition,
    current: ResultPosition,
) -> bool {
    admitted.expected_seq == admitted.last_seq
        && admitted.last_seq >= 0
        && admitted.last_seq as u64 == failure_seq
        && admitted.expected_revision.checked_add(1) == Some(admitted.result_revision)
        && latest.result_revision >= admitted.result_revision
        && latest.last_seq >= admitted.last_seq
        && retained.revision <= current.revision
        && retained.sequence <= current.sequence
}
