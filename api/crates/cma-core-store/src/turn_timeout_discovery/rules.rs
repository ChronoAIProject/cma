//! Retained row selection and strict due-page projection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_SIZE: u32 = 32;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const INDEX_NAME: &str = "agents_turn_policy_due";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const STATE: &str = "record.conversation.turn_timeout.disposition.state";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const DEADLINE: &str = "record.conversation.turn_timeout.deadline_at_ms";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DuePage<'a> {
    pub cutoff_ms: i64,
    pub after: Option<(i64, &'a str)>,
    pub state_field: &'static str,
    pub deadline_field: &'static str,
    pub id_field: &'static str,
    pub state: &'static str,
    pub due_operator: &'static str,
    pub continuation_operator: &'static str,
    pub alternatives_operator: &'static str,
    pub index: &'static str,
    pub rows: u32,
    pub query_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures due_turn_page_rule(floor, cutoff_ms, after, plan)))]
pub fn due_page(floor: bool, cutoff_ms: i64, after: Option<(i64, &str)>) -> Option<DuePage<'_>> {
    if !floor {
        return None;
    }
    Some(DuePage {
        cutoff_ms,
        after,
        state_field: STATE,
        deadline_field: DEADLINE,
        id_field: "_id",
        state: "armed",
        due_operator: "$lte",
        continuation_operator: "$gt",
        alternatives_operator: "$or",
        index: INDEX_NAME,
        rows: PAGE_SIZE,
        query_seconds: 1,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures due_turn_candidate_rule(id, deadline_ms, result)))]
pub fn due_candidate(id: Option<&str>, deadline_ms: Option<i64>) -> Option<(&str, i64)> {
    Some((id?, deadline_ms?))
}
