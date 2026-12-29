//! Decisions applied by account record erasure and retirement adapters.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("erasure_spec.rs");

/// Protect an organization sandbox or a row linked to a protected resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures protection_rule(organization_sandbox, protected_link, result)))]
pub fn protects_record(organization_sandbox: bool, protected_link: bool) -> bool {
    organization_sandbox || protected_link
}

/// Retain the account's billing state until pending delivery and windows settle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures billing_rule(pending, windows, result)))]
pub fn unsettled_billing(pending: bool, windows: usize) -> bool {
    pending || windows > 0
}

/// A missing or malformed timestamp supplies no authority to purge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grace_rule(purge_after_ms, observed_ms, result)))]
pub fn purge_deadline_elapsed(purge_after_ms: Option<i64>, observed_ms: Option<i64>) -> bool {
    matches!((purge_after_ms, observed_ms), (Some(deadline), Some(now)) if deadline <= now)
}

/// Admit a purge only from the exact retired revision after grace and revocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_snapshot_rule(revision, expected, retired, revocations_clear, grace_elapsed, result)))]
pub fn purge_snapshot_admitted(
    revision: u64,
    expected: u64,
    retired: bool,
    revocations_clear: bool,
    grace_elapsed: bool,
) -> bool {
    revision == expected && retired && revocations_clear && grace_elapsed
}

/// Allow a retired sandbox to proceed to verification of its sealed custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_custody_rule(retired, runtime_retained, home_retained, archive_holds, result)))]
pub fn retirement_custody_ready(
    retired: bool,
    runtime_retained: bool,
    home_retained: bool,
    archive_holds: bool,
) -> bool {
    retired && !runtime_retained && !home_retained && !archive_holds
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParentFence<T> {
    Equals(T),
    Absent,
}

/// Fence the parent against every retirement field used by supplemental debt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_fields_rule(claim_field, result@)))]
pub fn retirement_parent_fields(claim_field: &str) -> [&str; 5] {
    [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "purge_after",
        claim_field,
        "credential_issuance_fence",
    ]
}

/// Fence on the exact observed value, including the absence of a field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_fence_rule(observed, result)))]
pub fn retirement_parent_field<T>(observed: Option<T>) -> ParentFence<T> {
    match observed {
        Some(value) => ParentFence::Equals(value),
        None => ParentFence::Absent,
    }
}

/// Require the supplemental-debt update to match exactly one checked parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_match_rule(matched, result)))]
pub fn retirement_parent_fenced(matched: u64) -> bool {
    matched == 1
}

/// Redact the two identity-bearing fields of a stored comment receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures comment_receipt_rule(author, body, removed_subject, deleted_author, result)))]
pub fn redact_comment_receipt(
    author: String,
    body: String,
    removed_subject: bool,
    deleted_author: &str,
) -> (String, String) {
    if removed_subject {
        (deleted_author.to_owned(), String::new())
    } else {
        (author, body)
    }
}

/// A deletion may run only when scheduled and free of a live lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures work_due_rule(running, ready, lease_expired, result)))]
pub fn work_due(running: bool, ready: bool, lease_expired: Option<bool>) -> bool {
    running && ready && !matches!(lease_expired, Some(false))
}

/// Every destructive effect must own the current, unexpired deletion fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_fence_rule(running, lease, requested, result)))]
pub fn live_erasure_fence(running: bool, lease: Option<(u64, bool)>, requested: u64) -> bool {
    running && matches!(lease, Some((actual, live)) if actual == requested && live)
}

/// A tombstone can replace the live identity only after a clean final scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_rule(last_step, clean_scan, retention, result)))]
pub fn completion_permitted(last_step: bool, clean_scan: Option<bool>, retention: bool) -> bool {
    last_step && clean_scan == Some(true) && retention
}
