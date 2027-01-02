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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_ready_open_record_result(expected, observed, same_provenance, expected_digest, observed_digest, result)))]
pub fn startup_ready_open_record(
    expected: ReadyOpenIdentity<'_>,
    observed: ReadyOpenIdentity<'_>,
    same_provenance: bool,
    expected_digest: &str,
    observed_digest: Option<&str>,
) -> ReadyOpenCheck {
    if !same_provenance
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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_ready_log_pair_result(exact_entries, recorded_second, current_head, result)))]
pub fn startup_ready_log_pair(
    exact_entries: bool,
    recorded_second: u64,
    current_head: u64,
) -> bool {
    exact_entries && current_head >= recorded_second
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
