//! Exact refresh-round admission and member selection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemberFilter<'a> {
    pub id_field: &'static str,
    pub member: &'a str,
    pub draining_field: &'static str,
    pub draining: bool,
    pub protocol_field: &'static str,
    pub protocol: i64,
    pub expiry_field: &'static str,
    pub type_operator: &'static str,
    pub expiry_type: &'static str,
    pub expression: &'static str,
    pub comparison: &'static str,
    pub expiry_reference: &'static str,
    pub current_time: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures refresh_round_time_rule(remaining_ms, valid)))]
pub fn refresh_round_time_available(remaining_ms: u128) -> bool {
    remaining_ms > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_round_successor_rule(current, result)))]
pub fn next_refresh_round(current: i64) -> Option<i64> {
    current.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures refresh_member_filter_rule(member, protocol, plan)))]
pub fn refresh_member_plan(member: &str, protocol: i64) -> MemberFilter<'_> {
    MemberFilter {
        id_field: "_id",
        member,
        draining_field: "draining",
        draining: false,
        protocol_field: "protocol",
        protocol,
        expiry_field: "expires_at",
        type_operator: "$type",
        expiry_type: "date",
        expression: "$expr",
        comparison: "$gt",
        expiry_reference: "$expires_at",
        current_time: "$$NOW",
    }
}
