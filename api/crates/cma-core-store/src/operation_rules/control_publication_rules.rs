//! Stored lease and history evidence for Agent control transactions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_publication_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseField<'a, T> {
    Equal(&'a T),
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LeaseFields<'a, T> {
    pub id: Option<&'a T>,
    pub kind: Option<&'a T>,
    pub fence: Option<&'a T>,
    pub owner: Option<&'a T>,
    pub deadline: Option<&'a T>,
    pub phase: Option<&'a T>,
    pub admitted: Option<&'a T>,
    pub expiry: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct LeaseFilter<'a, T> {
    pub held: [(&'static str, &'a T); 6],
    pub origin: (&'static str, LeaseField<'a, T>),
    pub minimum: (&'static str, &'static str, i64),
}

// Rule — Require every held field in order, match the original fence or its absence exactly and permit only a nondecreasing expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(filter => ensures control_lease_filter_rule(input, filter)))]
pub fn lease_filter<T>(input: LeaseFields<'_, T>) -> Option<LeaseFilter<'_, T>> {
    let held = [
        ("op_lease.op_id", input.id?),
        ("op_lease.op_kind", input.kind?),
        ("op_lease.op_fence", input.fence?),
        ("op_lease.owner_member", input.owner?),
        ("op_lease.deadline_at_ms", input.deadline?),
        ("op_lease.phase", input.phase?),
    ];
    let origin = match input.admitted {
        Some(value) => LeaseField::Equal(value),
        None => LeaseField::Absent,
    };
    Some(LeaseFilter {
        held,
        origin: ("op_lease.admitted_fence", origin),
        minimum: ("$gte", "$op_lease.lease_until_ms", input.expiry),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacySummary<'a, T> {
    Use(&'a T),
    Scan,
}

// Rule — Reuse only a present summary with valid semantic evidence. Otherwise scan the complete history.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures control_summary_rule(summary, step)))]
pub fn legacy_summary<T>(summary: Option<(&T, Option<bool>)>) -> LegacySummary<'_, T> {
    match summary {
        Some((summary, Some(true))) => LegacySummary::Use(summary),
        _ => LegacySummary::Scan,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyTail {
    ReadTail,
    NoMatch,
    Verified,
}

// Rule — Only an integrity record that matches the published head permits a tail read. A missing verified tail is distinct from a verified empty tail.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures control_tail_rule(integrity, head, observed, expected, same, step)
))]
pub fn legacy_tail<T>(
    integrity: bool,
    head: bool,
    observed: Option<Option<&T>>,
    expected: Option<&T>,
    same: bool,
) -> LegacyTail {
    if !integrity || !head {
        return LegacyTail::NoMatch;
    }
    match observed {
        None => LegacyTail::ReadTail,
        Some(None) if expected.is_none() => LegacyTail::Verified,
        Some(Some(_)) if expected.is_some() && same => LegacyTail::Verified,
        Some(_) => LegacyTail::NoMatch,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyWriteStep {
    LoadSummary,
    CarryIntegrity,
    PrepareHistory,
    WriteRow,
    InsertHistory,
    Published,
    RowOnly,
    Unsettled,
    Conflict,
}

// Rule — Require valid semantic history for an append, then match the Agent update before inserting any log records.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures control_legacy_write_rule(logs, semantic, prepared, matched, inserted, step)))]
pub fn legacy_write_step(
    logs: bool,
    semantic: Option<bool>,
    prepared: bool,
    matched: Option<u64>,
    inserted: bool,
) -> LegacyWriteStep {
    if logs {
        match semantic {
            None => return LegacyWriteStep::LoadSummary,
            Some(false) => return LegacyWriteStep::Unsettled,
            Some(true) => {}
        }
    }
    if !prepared {
        return if logs {
            LegacyWriteStep::PrepareHistory
        } else {
            LegacyWriteStep::CarryIntegrity
        };
    }
    match matched {
        None => LegacyWriteStep::WriteRow,
        Some(1) if !logs => LegacyWriteStep::RowOnly,
        Some(1) if inserted => LegacyWriteStep::Published,
        Some(1) => LegacyWriteStep::InsertHistory,
        Some(_) => LegacyWriteStep::Conflict,
    }
}

// Rule — Use the Agent observed by the transaction to capture its history.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures control_capture_source_rule(observed, source)))]
pub fn control_capture_source<'a, A>(observed: &'a A, _earlier: &'a A) -> &'a A {
    observed
}
