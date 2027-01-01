//! Qualify the admission and latest publication attached to a recovery carrier.

use super::{
    current_result::ResultPosition,
    result_rules::{recovery_identity_matches, RecoveryIdentity, RecoveryPublication},
};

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

/// Everything that ties the two publications of a recovery to one Agent. Each pair is the stored value and the expected one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecoveryBinding<'a> {
    pub agent: RecoveryIdentity<'a>,
    pub request: RecoveryIdentity<'a>,
    pub incarnation: (&'a str, &'a str),
    pub key: (&'a str, &'a str),
    pub admitted: RecoveryPublication<'a>,
    pub latest: RecoveryPublication<'a>,
    pub failure_seq: u64,
    pub retained: ResultPosition,
    pub current: ResultPosition,
}

// Rule — A receipt belongs to this recovery only with the original Agent, the incarnation and key of its step, and the positions of its admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_bound_rule(binding, result)))]
pub fn recovery_receipt_bound(binding: &RecoveryBinding<'_>) -> bool {
    recovery_identity_matches(binding.agent, binding.request)
        && recovery_receipt_source_matches(
            binding.incarnation.0,
            binding.key.0,
            binding.incarnation.1,
            binding.key.1,
        )
        && recovery_receipt_lineage_matches(
            binding.admitted,
            binding.latest,
            binding.failure_seq,
            binding.retained,
            binding.current,
        )
}

// Rule — At the retained position the Agent still has the retained digest. The digest is asked for only there, and its error is passed on.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires retained ==> digest.requires(()) && single_digest_answer(digest),
    ensures recovery_digest_kept_rule(retained, digest, result),
))]
pub fn recovery_digest_kept<E, F: FnOnce() -> Result<bool, E>>(
    retained: bool,
    digest: F,
) -> Result<bool, E> {
    if retained {
        digest()
    } else {
        Ok(true)
    }
}
