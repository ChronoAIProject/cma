//! Exact query inputs for retained Agent log reads.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentPoint<'a> {
    pub identity: (&'static str, &'a str),
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_point_query(row_id, snapshot, plan)))]
pub fn agent_point(row_id: &str, snapshot: bool) -> AgentPoint<'_> {
    AgentPoint {
        identity: ("_id", row_id),
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyPoint<F> {
    pub filter: F,
    pub projection: Option<(&'static str, i32)>,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_legacy_point_query(filter, id_only, snapshot, plan)))]
pub fn legacy_point<F>(filter: F, id_only: bool, snapshot: bool) -> LegacyPoint<F> {
    LegacyPoint {
        filter,
        projection: if id_only { Some(("_id", 1)) } else { None },
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Presence {
    pub collation_locale: &'static str,
    pub omit: (&'static str, i32),
    pub witness: (&'static str, &'static str, bool),
    pub timeout_seconds: u64,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_presence_query(snapshot, plan)))]
pub fn presence(snapshot: bool) -> Presence {
    Presence {
        collation_locale: "simple",
        omit: ("_id", 0),
        witness: ("found", "$literal", true),
        timeout_seconds: 5,
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Scan<F> {
    pub filter: F,
    pub sort: (&'static str, i32),
    pub limit: i64,
    pub batch: Option<u32>,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_captured_points_query(filter, snapshot, plan)))]
pub fn captured_points<F>(filter: F, snapshot: bool) -> Scan<F> {
    Scan {
        filter,
        sort: ("seq", 1),
        limit: 33,
        batch: Some(32),
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Preview<F, P, S, H> {
    pub filter: F,
    pub projection: P,
    pub sort: Option<S>,
    pub skip: Option<u64>,
    pub hint: Option<H>,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_preview_query(filter, projection, sort, offset, hint, plan)))]
pub fn preview<F, P, S, H>(
    filter: F,
    projection: P,
    sort: Option<S>,
    offset: u64,
    hint: Option<H>,
) -> Preview<F, P, S, H> {
    Preview {
        filter,
        projection,
        sort,
        skip: if offset == 0 { None } else { Some(offset) },
        hint,
        snapshot: true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_legacy_scan_query(agent_id, limit, batch, snapshot, plan)))]
pub fn legacy_scan(
    agent_id: &str,
    limit: i64,
    batch: Option<u32>,
    snapshot: bool,
) -> Scan<(&'static str, &str)> {
    Scan {
        filter: ("agent_id", agent_id),
        sort: ("seq", 1),
        limit,
        batch,
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SegmentRows<'a> {
    pub identity: (&'static str, &'a str),
    pub sequence: &'static str,
    pub lower: (&'static str, i64),
    pub upper: (&'static str, i64),
    pub sort: i32,
    pub index: &'static str,
    pub limit: i64,
    pub batch: u32,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_segment_rows_query(agent_id, start, end, snapshot, plan)))]
pub fn segment_rows(agent_id: &str, start: i64, end: i64, snapshot: bool) -> SegmentRows<'_> {
    SegmentRows {
        identity: ("agent_id", agent_id),
        sequence: "seq",
        lower: ("$gte", start),
        upper: ("$lte", end),
        sort: 1,
        index: "agent_log_sequence",
        limit: crate::rules::SEGMENT_MAX_ENTRIES + 1,
        batch: 64,
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SourceKey<'a> {
    pub field: &'static str,
    pub id: &'a str,
    pub suffix: &'static str,
    pub index: &'a str,
    pub presence: Presence,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_source_key_query(agent_id, index, snapshot, plan)))]
pub fn source_key<'a>(agent_id: &'a str, index: &'a str, snapshot: bool) -> SourceKey<'a> {
    SourceKey {
        field: "agent_id",
        id: agent_id,
        suffix: "\0",
        index,
        presence: presence(snapshot),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OutsideRange<'a> {
    pub identity: (&'static str, &'a str),
    pub sequence: &'static str,
    pub either: &'static str,
    pub below: (&'static str, i64),
    pub above: (&'static str, i64),
    pub index: &'static str,
    pub presence: Presence,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_outside_range_query(agent_id, last_seq, snapshot, plan)))]
pub fn outside_range(agent_id: &str, last_seq: i64, snapshot: bool) -> OutsideRange<'_> {
    OutsideRange {
        identity: ("agent_id", agent_id),
        sequence: "seq",
        either: "$or",
        below: ("$lt", 1),
        above: ("$gt", last_seq),
        index: "agent_log_sequence",
        presence: presence(snapshot),
    }
}
