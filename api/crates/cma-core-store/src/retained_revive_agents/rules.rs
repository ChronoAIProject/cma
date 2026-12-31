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

/// Rule — A Workspace of the Pause roster belongs to the paused Sandbox and its owner.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures roster_workspace_rule(stored, sandbox_id, owner, accepted)))]
pub fn roster_workspace_matches(stored: (&str, &str), sandbox_id: &str, owner: &str) -> bool {
    stored.0 == sandbox_id && stored.1 == owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SettlementOperation<'a> {
    pub id: &'a str,
    pub kind: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SettlementLease<'a> {
    pub operation: SettlementOperation<'a>,
    pub fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SettlementRequest<'a> {
    pub operation: SettlementOperation<'a>,
    pub predecessor: Option<SettlementOperation<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReadyAgentSettlement<'a> {
    Skip,
    Conflict,
    Record { operation_id: &'a str, fence: u64 },
}

/// An attached Ready publication settles the paused child's own operation and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_agent_settlement_rule(current_status, next_status, lease, request, result)))]
pub fn ready_agent_settlement<'a>(
    current_status: &str,
    next_status: &str,
    lease: Option<&SettlementLease<'a>>,
    request: Option<&SettlementRequest<'_>>,
) -> ReadyAgentSettlement<'a> {
    let Some(request) = request else {
        return ReadyAgentSettlement::Skip;
    };
    if next_status != "ready" {
        return ReadyAgentSettlement::Skip;
    }
    let Some(lease) = lease else {
        return ReadyAgentSettlement::Conflict;
    };
    let operation = &lease.operation;
    let requested =
        operation.kind == request.operation.kind && operation.id == request.operation.id;
    let predecessor = match &request.predecessor {
        Some(prior) => operation.kind == prior.kind && operation.id == prior.id,
        None => false,
    };
    if current_status != "paused" || lease.fence == 0 || !(requested || predecessor) {
        return ReadyAgentSettlement::Conflict;
    }
    ReadyAgentSettlement::Record {
        operation_id: operation.id,
        fence: lease.fence,
    }
}

/// Rule — A page is complete when the probe finds no further Agent. A further row needs a valid ID to count.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures retained_page_rule(further, complete)))]
pub fn retained_page_complete<I, E>(further: Option<Result<I, E>>) -> Result<bool, E> {
    match further {
        None => Ok(true),
        Some(Ok(_)) => Ok(false),
        Some(Err(error)) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RosterStep {
    Complete,
    ReadNext,
    Conflict,
}

/// Rule — A roster ends when no profile waits. A short page that leaves one waiting is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures roster_step_rule(pending, rows, page_size, step)))]
pub fn roster_step(pending: bool, rows: usize, page_size: u32) -> RosterStep {
    if !pending {
        RosterStep::Complete
    } else if revive_agent_slot_available(rows, page_size) {
        RosterStep::Conflict
    } else {
        RosterStep::ReadNext
    }
}
