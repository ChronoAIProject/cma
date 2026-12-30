#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Diagnose only observed, nonpositive command-lane counters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == invalid_lane_counters_rule(last, next)))]
pub fn invalid_counters(last: Option<i64>, next: Option<i64>) -> bool {
    matches!(last, Some(n) if n < 1) || matches!(next, Some(n) if n < 1)
}

// Rule — A missing next fence defaults to one. Both decoded counters must be positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lane_counters_rule(last, next, result)))]
pub fn decode_counters(last: i64, next: Option<i64>) -> Option<(u64, u64)> {
    let next = next.unwrap_or(1);
    if last < 1 || next < 1 {
        return None;
    }
    Some((last as u64, next as u64))
}

// Rule — Preserve both counter values when they fit the signed BSON integer range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lane_encoding_rule(last, next, result)))]
pub fn encode_counters(last: u64, next: u64) -> Option<(i64, i64)> {
    if last > i64::MAX as u64 || next > i64::MAX as u64 {
        return None;
    }
    Some((last as i64, next as i64))
}

// Rule — Accept a lane only under the requested Agent ID and schema version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == lane_header_rule(stored_id, agent_id, stored_version, version)))]
pub fn lane_header_matches(
    stored_id: Option<&str>,
    agent_id: &str,
    stored_version: Option<i64>,
    version: i64,
) -> bool {
    let Some(id) = stored_id else { return false };
    stored_version == Some(version) && id == agent_id
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaneLeaseFacts<'a> {
    pub retained_agent_id: &'a str,
    pub fence: u64,
    pub expiry_valid: bool,
}

// Rule — An observed lease must belong to the lane and precede its next fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == lane_lease_rule(lease, agent_id, next_fence)))]
pub fn valid_lane_lease(lease: LaneLeaseFacts<'_>, agent_id: &str, next_fence: u64) -> bool {
    lease.retained_agent_id == agent_id
        && lease.fence != 0
        && lease.fence < next_fence
        && lease.expiry_valid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DestructiveKind {
    Stop,
    Delete,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SettlementStatus {
    Stopping,
    Stopped,
    Deleting,
    Deleted,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SettlementLease<'a> {
    Missing,
    Malformed,
    Current {
        stored_op_id: &'a str,
        kind: DestructiveKind,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SettlementVerdict {
    Allowed,
    Stale,
    Corrupt,
}

// Rule — Require a matching destructive lease and the corresponding Agent status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures destructive_settlement_rule(requested_op_id, lease, status, result)))]
pub fn destructive_settlement(
    requested_op_id: &str,
    lease: SettlementLease<'_>,
    status: Option<SettlementStatus>,
) -> SettlementVerdict {
    let (stored_op_id, kind) = match lease {
        SettlementLease::Missing => return SettlementVerdict::Stale,
        SettlementLease::Malformed => return SettlementVerdict::Corrupt,
        SettlementLease::Current { stored_op_id, kind } => (stored_op_id, kind),
    };
    let Some(status) = status else {
        return SettlementVerdict::Corrupt;
    };
    if requested_op_id.is_empty() || requested_op_id != stored_op_id {
        return SettlementVerdict::Stale;
    }
    match (kind, status) {
        (DestructiveKind::Stop, SettlementStatus::Stopping | SettlementStatus::Stopped)
        | (DestructiveKind::Delete, SettlementStatus::Deleting | SettlementStatus::Deleted) => {
            SettlementVerdict::Allowed
        }
        _ => SettlementVerdict::Stale,
    }
}
