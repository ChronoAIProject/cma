//! The stable storage record of a prepared lane target.

use crate::warm_pool::WarmPoolLane;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_target_identity_spec.rs");

/// The publisher requires its requested count. Slot commits use the stored positive capacity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreparedTargetCount {
    Exact(i32),
    Capacity,
}

/// The scalars read from the same BSON document as the whole-plan comparison.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedTargetReadback<'a> {
    pub id: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub target: Option<i64>,
    pub schema: Option<i64>,
    pub same_bson_plan: bool,
}

/// Rule — Qualify the named target, schema and present BSON plan before returning its count.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_target_readback_rule(id, schema, count, observed, result),
))]
pub fn qualify_prepared_target_readback(
    id: &str,
    schema: i64,
    count: PreparedTargetCount,
    observed: &PreparedTargetReadback<'_>,
) -> Option<i64> {
    if !matches!(observed.id, Some(stored) if stored == id)
        || !matches!(observed.kind, Some(kind) if kind == "target")
        || observed.schema != Some(schema)
        || !observed.same_bson_plan
    {
        return None;
    }
    let target = observed.target?;
    match count {
        PreparedTargetCount::Exact(expected) if target == expected as i64 => Some(target),
        PreparedTargetCount::Capacity if target > 0 && target <= i32::MAX as i64 => Some(target),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(id => ensures prepared_target_document_id_rule(lane, id)))]
pub fn prepared_target_document_id(lane: WarmPoolLane) -> &'static str {
    match lane {
        WarmPoolLane::Agent => "target",
        WarmPoolLane::Machine => "machine-target",
    }
}
