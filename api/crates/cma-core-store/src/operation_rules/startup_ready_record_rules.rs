//! Decisions tying the Ready writer and readback to the recorded Open and logs.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_ready_record_rules_spec.rs");

/// Fields from the pinned Open payload and from the Ready claim and receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReadyOpenIdentity<'a> {
    pub key: &'a str,
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub base: &'a str,
}

/// Compare the recorded request only after the provenance and identity match.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadyOpenCheck {
    Refuse,
    ReadDigest,
    Exact,
}

// Rule — Require the exact pinned Open provenance and all five identity fields before reading the request digest. Only the exact digest permits Ready.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires ready_comparison_bound(Some(provenance.0), provenance.1, compare),
    ensures startup_ready_open_record_result(expected, observed, provenance, compare, expected_digest, observed_digest, result),
))]
pub fn startup_ready_open_record<T, F: FnOnce(T, T) -> bool>(
    expected: ReadyOpenIdentity<'_>,
    observed: ReadyOpenIdentity<'_>,
    provenance: (T, Option<T>),
    compare: F,
    expected_digest: &str,
    observed_digest: Option<&str>,
) -> ReadyOpenCheck {
    if !ready_record_equal(Some(provenance.0), provenance.1, compare)
        || observed.key != expected.key
        || observed.agent != expected.agent
        || observed.workspace != expected.workspace
        || observed.worktree != expected.worktree
        || observed.base != expected.base
    {
        return ReadyOpenCheck::Refuse;
    }
    match observed_digest {
        None => ReadyOpenCheck::ReadDigest,
        Some(digest) if digest == expected_digest => ReadyOpenCheck::Exact,
        Some(_) => ReadyOpenCheck::Refuse,
    }
}

/// Which timestamp text to keep when encoding the Ready row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadyTimestamp {
    Current,
    Proposed,
}

// Rule — Keep the current timestamp only if its parsed second is later. Preserve the proposed text on a tie, including two unreadable times.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_ready_timestamp_source_result(current, proposed, result)))]
pub fn startup_ready_timestamp_source(
    current: Option<u64>,
    proposed: Option<u64>,
) -> ReadyTimestamp {
    match (current, proposed) {
        (Some(current), Some(proposed)) if current > proposed => ReadyTimestamp::Current,
        (Some(_), None) => ReadyTimestamp::Current,
        _ => ReadyTimestamp::Proposed,
    }
}

// Rule — Both exact Ready log entries must match, and the current aggregate log head must cover the second entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires ready_comparison_bound(Some(entries.0), Some(entries.1), compare),
    ensures startup_ready_log_pair_result(entries, compare, recorded_second, current_head, result),
))]
pub fn startup_ready_log_pair<T, F: FnOnce(T, T) -> bool>(
    entries: (T, T),
    compare: F,
    recorded_second: u64,
    current_head: u64,
) -> bool {
    ready_record_equal(Some(entries.0), Some(entries.1), compare) && current_head >= recorded_second
}

/// The write selected after pinning the exact starting row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadyRowWrite {
    Superseded,
    ReadLogFormat,
    Legacy,
    Segmented,
}

// Rule — Pin exactly one Agent row before reading its log format. Use the segmented writer only for a present format; otherwise retain the legacy writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_ready_row_write_result(matched_rows, segmented, result)))]
pub fn startup_ready_row_write(matched_rows: u64, segmented: Option<bool>) -> ReadyRowWrite {
    if matched_rows != 1 {
        return ReadyRowWrite::Superseded;
    }
    match segmented {
        None => ReadyRowWrite::ReadLogFormat,
        Some(true) => ReadyRowWrite::Segmented,
        Some(false) => ReadyRowWrite::Legacy,
    }
}

/// Rule — Compare only the supplied pair of present records. Two absent records match; one absent record does not.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires ready_comparison_bound(expected, observed, compare),
    ensures ready_record_equality_result(expected, observed, compare, result),
))]
pub fn ready_record_equal<T, F: FnOnce(T, T) -> bool>(
    expected: Option<T>,
    observed: Option<T>,
    compare: F,
) -> bool {
    match (expected, observed) {
        (Some(expected), Some(observed)) => compare(expected, observed),
        (None, None) => true,
        _ => false,
    }
}

/// The parent identities and retained records read in the claim and production snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupParents<'a, R, H> {
    pub sandbox: &'a str,
    pub sandbox_created_at: &'a str,
    pub runtime: Option<R>,
    pub home: Option<H>,
    pub generation_high_water: u64,
    pub workspace: &'a str,
    pub workspace_name: &'a str,
    pub workspace_created_at: &'a str,
    pub sandbox_fence: Option<u64>,
    pub workspace_fence: Option<u64>,
    pub commit: Option<&'a str>,
}

/// Failure lineage checks parent identity. Ready also requires the original checkout.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StartupParentScope {
    Identity,
    Checkout,
}

// Rule — Require the complete parent identity, the original Runtime and Home, and both fences. Ready also checks the exact resolved commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires ready_comparison_bound(current.runtime, claimed.runtime, same_runtime),
        ready_comparison_bound(current.home, claimed.home, same_home),
    ensures startup_parents_match_result(current, claimed, scope, same_runtime, same_home, result),
))]
pub fn startup_parents_match<R, H, RuntimeEq, HomeEq>(
    current: StartupParents<'_, R, H>,
    claimed: StartupParents<'_, R, H>,
    scope: StartupParentScope,
    same_runtime: RuntimeEq,
    same_home: HomeEq,
) -> bool
where
    RuntimeEq: FnOnce(R, R) -> bool,
    HomeEq: FnOnce(H, H) -> bool,
{
    current.sandbox == claimed.sandbox
        && current.sandbox_created_at == claimed.sandbox_created_at
        && current.runtime.is_some()
        && ready_record_equal(current.runtime, claimed.runtime, same_runtime)
        && match (current.home, claimed.home) {
            (Some(current), Some(claimed)) => same_home(current, claimed),
            (None, None) => true,
            _ => false,
        }
        && current.generation_high_water == claimed.generation_high_water
        && current.workspace == claimed.workspace
        && current.workspace_name == claimed.workspace_name
        && current.workspace_created_at == claimed.workspace_created_at
        && current.sandbox_fence == claimed.sandbox_fence
        && current.workspace_fence == claimed.workspace_fence
        && (matches!(scope, StartupParentScope::Identity)
            || match (current.commit, claimed.commit) {
                (Some(current), Some(claimed)) => current == claimed,
                (None, None) => true,
                _ => false,
            })
}

/// Rule — Only a successfully decoded retained record supplies a value to Ready.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    startup_ready_decoded_record_result(observed, result),
))]
pub fn startup_ready_decoded_record<T, E>(observed: Option<Result<T, E>>) -> Option<T> {
    match observed {
        Some(Ok(value)) => Some(value),
        None | Some(Err(_)) => None,
    }
}

/// Rule — Preserve a missing source head, reject a present non-Int64 value,
/// and transmit the exact signed value of an Int64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    startup_ready_bson_log_head_result(raw, result),
))]
pub fn startup_ready_bson_log_head(
    raw: Option<Option<i64>>,
) -> super::startup_readback_rules::ReadyLogHead {
    use super::startup_readback_rules::ReadyLogHead;
    match raw {
        None => ReadyLogHead::Missing,
        Some(None) => ReadyLogHead::Invalid,
        Some(Some(value)) => ReadyLogHead::Recorded(value),
    }
}
