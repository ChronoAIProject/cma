use crate::agent_log_reader_rules::active_tail_fits;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("head_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditObservation<'a> {
    Unread,
    Absent,
    Record(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditPlan {
    Read,
    Clear,
    Quarantined,
}

/// A stored audit applies only to this incarnation. Reread older observations.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures captured_metadata_audit_rule(incarnation, audit, result),
))]
pub fn audit_plan(incarnation: &str, audit: AuditObservation<'_>) -> AuditPlan {
    match audit {
        AuditObservation::Absent => AuditPlan::Clear,
        AuditObservation::Record(Some(seen)) if seen == incarnation => AuditPlan::Quarantined,
        AuditObservation::Unread | AuditObservation::Record(_) => AuditPlan::Read,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HeadIdentity<'a, Sequence> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub revision: i64,
    pub sequence: Sequence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HeadDecision {
    Foreign,
    Capacity,
    Current,
}

/// Refuse identity disagreement before consulting the captured tail limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures captured_metadata_head_rule(expected, observed, entries, bytes, limits, result),
))]
pub fn head_decision(
    expected: HeadIdentity<'_, u64>,
    observed: HeadIdentity<'_, i64>,
    entries: i64,
    bytes: i64,
    limits: Option<(i64, i64)>,
) -> HeadDecision {
    if observed.agent != expected.agent
        || observed.incarnation != expected.incarnation
        || observed.revision != expected.revision
        || observed.sequence < 0
        || observed.sequence as u64 != expected.sequence
    {
        return HeadDecision::Foreign;
    }
    if active_tail_fits(entries, bytes, limits) {
        HeadDecision::Current
    } else {
        HeadDecision::Capacity
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SealObservation {
    Read,
    Clear,
    Unexpected,
}

/// An empty seal inventory can answer only for the first active ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures captured_metadata_seals_rule(prefetched, inventory_empty, ordinal, result),
))]
pub fn seal_plan(prefetched: Option<bool>, inventory_empty: bool, ordinal: i64) -> SealObservation {
    match prefetched {
        Some(true) => SealObservation::Unexpected,
        Some(false) => SealObservation::Clear,
        None if inventory_empty && ordinal == 0 => SealObservation::Clear,
        None => SealObservation::Read,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreationPlan<Row> {
    Skip,
    Read,
    Missing,
    Validate(Row),
}

/// Require a creation proof only for a nonempty unsealed source.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures captured_metadata_creation_rule(ordinal, sequence, prefetched, result),
))]
pub fn creation_plan<Row>(
    ordinal: i64,
    sequence: i64,
    prefetched: Option<Option<Row>>,
) -> CreationPlan<Row> {
    if ordinal != 0 || sequence <= 0 {
        return CreationPlan::Skip;
    }
    match prefetched {
        Some(Some(row)) => CreationPlan::Validate(row),
        Some(None) => CreationPlan::Missing,
        None => CreationPlan::Read,
    }
}
