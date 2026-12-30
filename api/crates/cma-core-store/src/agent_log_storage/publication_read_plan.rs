//! Read plans for the current publication, active tail, and captured points.

use crate::agent_log_reader_rules::PUBLICATION_WITNESS_ROWS;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("publication_read_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Publication<'a> {
    pub identity: (&'static str, &'a str),
    pub incarnation: (&'static str, &'a str),
    pub revision: (&'static str, &'static str, i64),
    pub direction: i32,
    pub index: &'a str,
    pub limit: i64,
    pub batch: u32,
    pub timeout_ms: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_publication_read(agent_id, incarnation, revision, index, plan)))]
pub fn publication<'a>(
    agent_id: &'a str,
    incarnation: &'a str,
    revision: i64,
    index: &'a str,
) -> Publication<'a> {
    Publication {
        identity: ("agent_id", agent_id),
        incarnation: ("incarnation", incarnation),
        revision: ("head_revision", "$lte", revision),
        direction: -1,
        index,
        limit: -(PUBLICATION_WITNESS_ROWS as i64),
        batch: PUBLICATION_WITNESS_ROWS as u32,
        timeout_ms: 1000,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TailFilter<'a> {
    pub identity: (&'static str, &'a str),
    pub sequence: &'static str,
    pub lower: (&'static str, i64),
    pub upper: (&'static str, i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_active_tail_range(agent_id, first, last, plan)))]
pub fn tail_filter(agent_id: &str, first: i64, last: i64) -> TailFilter<'_> {
    TailFilter {
        identity: ("agent_id", agent_id),
        sequence: "seq",
        lower: ("$gte", first),
        upper: ("$lte", last),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActiveTail<'a> {
    pub filter: TailFilter<'a>,
    pub order: i32,
    pub limit: i64,
    pub batch: u32,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_active_tail_read(agent_id, first, last, with_witness, snapshot, plan)))]
pub fn active_tail(
    agent_id: &str,
    first: i64,
    last: i64,
    with_witness: i64,
    snapshot: bool,
) -> ActiveTail<'_> {
    ActiveTail {
        filter: tail_filter(agent_id, first, last),
        order: 1,
        limit: with_witness,
        batch: 64,
        snapshot,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Point<'a> {
    pub identity: (&'static str, &'a str),
    pub sequence: (&'static str, i64),
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures agent_log_captured_point_read(agent_id, seq, snapshot, plan)))]
pub fn captured_point(agent_id: &str, seq: i64, snapshot: bool) -> Point<'_> {
    Point {
        identity: ("agent_id", agent_id),
        sequence: ("seq", seq),
        snapshot,
    }
}
