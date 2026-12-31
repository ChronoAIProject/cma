//! Publication and replay decisions over held skill installation evidence.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_publication_spec.rs");

/// Publication requires all five stored fields to identify the exact expected installation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures published_receipt_rule(observed, expected, result)))]
pub fn published_receipt(observed: Option<(&str, &str, &str, &str, &str)>, expected: (&str, &str, &str, &str, &str)) -> bool {
    match observed {
        Some(fields) => fields.0 == expected.0 && fields.1 == expected.1
            && fields.2 == expected.2 && fields.3 == expected.3 && fields.4 == expected.4,
        None => false,
    }
}

/// A damaged journal is tolerable only after a verified publication with no outstanding displacement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proof_optional_rule(published, pending, result)))]
pub fn proof_optional(published: bool, pending: Option<(u64, u64)>) -> bool {
    published && pending.is_none()
}

/// The installed receipt needs either current publication custody or a validated predecessor replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_authorized_rule(published, predecessor, result)))]
pub fn replay_authorized(published: bool, predecessor: bool) -> bool {
    published || predecessor
}

/// A comparison digest binds publication to a live private reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_needed_rule(comparison, reserved, result)))]
pub fn reservation_needed(comparison: Option<&str>, reserved: bool) -> bool {
    reserved || comparison.is_none()
}

/// Recheck durable evidence only for a terminal replacement failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_evidence_rule(retryable, result)))]
pub fn terminal_evidence(retryable: Option<bool>) -> bool {
    matches!(retryable, Some(false))
}

/// Only the exact unavailable archive code maps to the previous archive refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures previous_unavailable_rule(code, result)))]
pub fn previous_unavailable(code: &str) -> bool {
    code == "skill_unavailable"
}

/// Only a retryable preparation failure before proof publication consults the attempt journal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_budget_rule(before, retryable, result)))]
pub fn retry_budget(before: bool, retryable: Option<bool>) -> bool {
    before && matches!(retryable, Some(true))
}

/// Keep prior content by default and require a recorded directory before attempting cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discard_previous_rule(retain, identity, result)))]
pub fn discard_previous(retain: bool, identity: Option<(u64, u64)>) -> bool {
    !retain && identity.is_some()
}

/// Every required entry needs the same kind and digest, including an explicit directory entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_member_rule(observed, expected, result)))]
pub fn archive_member(observed: Option<Option<&str>>, expected: Option<&str>) -> bool {
    match (observed, expected) {
        (Some(Some(file)), Some(digest)) => file == digest,
        (Some(None), None) => true,
        _ => false,
    }
}

/// After all required members match, a different entry count requires retention.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retain_extras_rule(observed, expected, result)))]
pub fn retain_extras(observed: usize, expected: usize) -> bool {
    observed != expected
}

/// A comparison prefix may reach both the byte and separator limits exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures comparison_path_rule(length, separators, result)))]
pub fn comparison_path(length: usize, separators: usize) -> bool {
    length <= 4096 && separators <= 64
}

/// Only the root installation marker is special, nested marker names are ordinary entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures root_marker_rule(length, name, marker, result)))]
pub fn root_marker(length: usize, name: &str, marker: &str) -> bool {
    length == 0 && name == marker
}

/// Digest publication requires the original length and both timestamp pairs after the read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_unchanged_rule(before, after, result)))]
pub fn file_unchanged(before: (u64, i64, i64, i64, i64), after: (u64, i64, i64, i64, i64)) -> bool {
    before.0 == after.0 && before.1 == after.1 && before.2 == after.2
        && before.3 == after.3 && before.4 == after.4
}
