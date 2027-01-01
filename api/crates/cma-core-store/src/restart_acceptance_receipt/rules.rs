use cma_types::content_digest::order::compare;
use std::cmp::Ordering;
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

/// The three fields that identify the original Restart claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiptKey<'a> {
    pub subject: &'a str,
    pub operation: &'a str,
    pub key: &'a str,
}

/// Exact field observations from the retained BSON `_id`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredKey<'a> {
    pub count: usize,
    pub subject: Option<&'a str>,
    pub operation: Option<&'a str>,
    pub key: Option<&'a str>,
}

/// Refuse malformed envelopes before considering conflicts on their fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_header_rule(stored, schema, fingerprint, claim, expected_schema, expected_fingerprint, result)))]
pub fn receipt_header(
    stored: Option<StoredKey<'_>>,
    schema: Option<i64>,
    fingerprint: Option<&[u8]>,
    claim: ReceiptKey<'_>,
    expected_schema: i64,
    expected_fingerprint: &[u8],
) -> Header {
    let Some(key) = stored else {
        return Header::Corrupt;
    };
    if key.count != 3
        || !matches!(key.subject, Some(subject) if subject == claim.subject)
        || !matches!(key.operation, Some(operation) if operation == claim.operation)
        || !matches!(key.key, Some(value) if value == claim.key)
        || schema != Some(expected_schema)
    {
        return Header::Corrupt;
    }
    let Some(fingerprint) = fingerprint else {
        return Header::Corrupt;
    };
    let ordering = compare(fingerprint, expected_fingerprint);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use cma_types::content_digest::order::{first_difference, symbol};
        match ordering {
            Ordering::Equal => assert(fingerprint@ =~= expected_fingerprint@),
            Ordering::Less => {
                let i = choose |i: int| first_difference(fingerprint@, expected_fingerprint@, i);
                assert(symbol(fingerprint@, i) < symbol(expected_fingerprint@, i));
                assert(fingerprint@ != expected_fingerprint@);
            },
            Ordering::Greater => {
                let i = choose |i: int| first_difference(expected_fingerprint@, fingerprint@, i);
                assert(symbol(expected_fingerprint@, i) < symbol(fingerprint@, i));
                assert(fingerprint@ != expected_fingerprint@);
            },
        }
    }
    if matches!(ordering, Ordering::Equal) {
        Header::ReadOutcome
    } else {
        Header::Conflict
    }
}

/// A replayed acceptance names the operation derived from its original claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_operation_rule(stored, expected, result)))]
pub fn replay_operation(stored: &str, expected: &str) -> bool {
    stored == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoricalSource<'a> {
    pub fields: usize,
    pub conversation: Option<&'a str>,
    pub runtime: bool,
    pub open: bool,
    pub close: bool,
    pub worktree: Option<u64>,
    pub workspace: Option<u64>,
    pub sandbox: Option<u64>,
}

/// Require the exact historical source fields and positive resource revisions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_historical_source_rule(source, result)))]
pub fn historical_source(source: HistoricalSource<'_>) -> bool {
    source.fields == 7
        && matches!(source.conversation, Some(conversation) if !conversation.is_empty())
        && source.runtime
        && source.open
        && source.close
        && matches!(source.worktree, Some(revision) if revision > 0)
        && matches!(source.workspace, Some(revision) if revision > 0)
        && matches!(source.sandbox, Some(revision) if revision > 0)
}
