//! Bounds and lineage of the Agents retained for Revive.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures revive_agent_query_limit_rule(capacity, limit)))]
pub fn revive_agent_query_limit(capacity: u32) -> i64 {
    capacity as i64 + 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures revive_agent_slot_rule(captured, capacity, available)))]
pub fn revive_agent_slot_available(captured: usize, capacity: u32) -> bool {
    captured < capacity as usize
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PausedAgentLineage<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub status: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures paused_agent_lineage_rule(lineage, sandbox_id, owner, accepted)))]
pub fn paused_agent_lineage_matches(
    lineage: &PausedAgentLineage<'_>,
    sandbox_id: &str,
    owner: &str,
) -> bool {
    lineage.sandbox_id == sandbox_id && lineage.owner == owner && lineage.status == "paused"
}
