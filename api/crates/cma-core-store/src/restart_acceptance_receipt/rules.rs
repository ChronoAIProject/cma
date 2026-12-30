#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Header {
    Corrupt,
    Conflict,
    ReadOutcome,
}

// Rule — Malformed envelopes precede fingerprint conflicts. Only the original claim can read its outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_header_rule(key, schema, expected_schema, fingerprint, result)))]
pub fn receipt_header(
    key: bool,
    schema: Option<i64>,
    expected_schema: i64,
    fingerprint: Option<bool>,
) -> Header {
    if !key || schema != Some(expected_schema) {
        return Header::Corrupt;
    }
    match fingerprint {
        None => Header::Corrupt,
        Some(false) => Header::Conflict,
        Some(true) => Header::ReadOutcome,
    }
}

// Rule — A replayed acceptance must name the operation derived from its original claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_operation_rule(stored, expected, result)))]
pub fn replay_operation(stored: &str, expected: &str) -> bool {
    stored == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoricalSource {
    pub fields: usize,
    pub conversation: bool,
    pub runtime: bool,
    pub open: bool,
    pub close: bool,
    pub worktree: Option<u64>,
    pub workspace: Option<u64>,
    pub sandbox: Option<u64>,
}

// Rule — Historical metadata comes from exactly the recognized source fields and positive resource revisions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_historical_source_rule(source, result)))]
pub fn historical_source(source: HistoricalSource) -> bool {
    source.fields == 7
        && source.conversation
        && source.runtime
        && source.open
        && source.close
        && matches!(source.worktree, Some(revision) if revision > 0)
        && matches!(source.workspace, Some(revision) if revision > 0)
        && matches!(source.sandbox, Some(revision) if revision > 0)
}
