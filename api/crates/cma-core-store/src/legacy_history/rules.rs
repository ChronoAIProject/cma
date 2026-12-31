#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A legacy allocation record must name the same allocation as the outer row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures legacy_history_allocation_rule(outer, inner, valid)))]
pub fn legacy_history_allocation(outer: &str, inner: Option<&str>) -> bool {
    match inner {
        Some(inner) => inner == outer,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyHistoryCount {
    Missing,
    Signed(i64),
    Invalid,
}

// Rule — Only a legacy row without policy can omit the signed count.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures legacy_history_count_rule(raw, policy_present, count)))]
pub fn legacy_history_count(raw: LegacyHistoryCount, policy_present: bool) -> Option<i64> {
    match raw {
        LegacyHistoryCount::Signed(value) if value >= 0 => Some(value),
        LegacyHistoryCount::Missing if !policy_present => Some(0),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacyReference<'a> {
    pub schema: u16,
    pub allocation: &'a str,
    pub kind: &'a str,
    pub target: &'a str,
    pub digest: &'a str,
}

// Rule — A stored reference replays only the same typed reference and outer allocation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(replayed => ensures legacy_history_replay_rule(expected, stored, outer, replayed)))]
pub fn legacy_history_replay(
    expected: LegacyReference<'_>,
    stored: LegacyReference<'_>,
    outer: Option<&str>,
) -> bool {
    if !legacy_history_allocation(expected.allocation, outer) {
        return false;
    }
    expected.schema == stored.schema
        && expected.allocation == stored.allocation
        && expected.kind == stored.kind
        && expected.target == stored.target
        && expected.digest == stored.digest
}

// Rule — An absent reference requires the immediate representable successor of the retained count.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures legacy_history_increment_rule(count, next)))]
pub fn legacy_history_increment(count: i64) -> Option<i64> {
    count.checked_add(1)
}

// Rule — Only a one-row match on the retained counter permits reference insertion.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures legacy_history_match_rule(matched, applied)))]
pub fn legacy_history_match(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacyPolicyField {
    pub key: &'static str,
    pub null_if_missing: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyPolicyLayout {
    pub tag: &'static str,
    pub fields: [LegacyPolicyField; 9],
}

// Rule — The original policy digest binds all nine ordered fields and tolerates only an absent predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(layout => ensures legacy_policy_layout_rule(layout)))]
pub fn legacy_policy_layout() -> LegacyPolicyLayout {
    LegacyPolicyLayout {
        tag: "channel-history-allocation-v1",
        fields: [
            LegacyPolicyField {
                key: "identity",
                null_if_missing: false,
            },
            LegacyPolicyField {
                key: "owner",
                null_if_missing: false,
            },
            LegacyPolicyField {
                key: "pin",
                null_if_missing: false,
            },
            LegacyPolicyField {
                key: "config",
                null_if_missing: false,
            },
            LegacyPolicyField {
                key: "first_source",
                null_if_missing: false,
            },
            LegacyPolicyField {
                key: "placement",
                null_if_missing: false,
            },
            LegacyPolicyField {
                key: "operation_id",
                null_if_missing: false,
            },
            LegacyPolicyField {
                key: "predecessor",
                null_if_missing: true,
            },
            LegacyPolicyField {
                key: "created_at_ms",
                null_if_missing: false,
            },
        ],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyPolicyGate {
    Reject,
    ComputeDigest,
    Retain,
}

// Rule — A matching allocation may compute its digest; retention also requires the exact digest and tag.
#[cfg_attr(verus_keep_ghost, verus_spec(gate => ensures legacy_policy_gate_rule(allocation, retained, digest, disposition, computed, gate)))]
pub fn legacy_policy_gate(
    allocation: &str,
    retained: Option<&str>,
    digest: Option<&str>,
    disposition: Option<&str>,
    computed: Option<&str>,
) -> LegacyPolicyGate {
    if !legacy_history_allocation(allocation, retained) {
        return LegacyPolicyGate::Reject;
    }
    let Some(computed) = computed else {
        return LegacyPolicyGate::ComputeDigest;
    };
    if legacy_history_allocation(computed, digest)
        && legacy_history_allocation("retain", disposition)
    {
        LegacyPolicyGate::Retain
    } else {
        LegacyPolicyGate::Reject
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyHistoryQuery<'a> {
    pub creation_field: &'static str,
    pub creates: bool,
    pub sandbox_field: &'static str,
    pub sandbox: &'a str,
    pub limit: i64,
}

// Rule — Select at most two legacy allocations that create the requested Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures legacy_history_query_rule(sandbox, query)))]
pub fn legacy_history_query(sandbox: &str) -> LegacyHistoryQuery<'_> {
    LegacyHistoryQuery {
        creation_field: "creates_sandbox",
        creates: true,
        sandbox_field: "record.placement.target.sandbox_id",
        sandbox,
        limit: 2,
    }
}

// Rule — Keep the original row only if no other allocation was already selected.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures legacy_history_select_rule(previous, row, selected)))]
pub fn legacy_history_select<T>(previous: Option<T>, row: T) -> Option<T> {
    match previous {
        None => Some(row),
        Some(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyTombstoneField<T> {
    pub key: &'static str,
    pub value: T,
}

// Rule — Project the exact tombstone identity fields in order and reject a missing field.
#[cfg_attr(verus_keep_ghost, verus_spec(material => ensures legacy_tombstone_material_rule(id, schema, object, material)))]
pub fn legacy_tombstone_material<T>(
    id: Option<T>,
    schema: Option<T>,
    object: Option<T>,
) -> Option<[LegacyTombstoneField<T>; 3]> {
    match (id, schema, object) {
        (Some(id), Some(schema), Some(object)) => Some([
            LegacyTombstoneField {
                key: "_id",
                value: id,
            },
            LegacyTombstoneField {
                key: "document_schema_version",
                value: schema,
            },
            LegacyTombstoneField {
                key: "object_key",
                value: object,
            },
        ]),
        _ => None,
    }
}
