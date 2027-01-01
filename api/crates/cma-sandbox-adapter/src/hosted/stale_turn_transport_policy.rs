//! Preserve the exact stale-turn transport, owner, target and response checks.
use cma_runtime_wire::provider_finality::digest;
#[cfg(verus_keep_ghost)]
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;
#[cfg(verus_keep_ghost)]
include!("stale_turn_transport_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures stale_turn_transport_rule(qualified, native, direct, allowed)))]
pub fn stale_turn_transport_allowed(qualified: bool, native: bool, direct: bool) -> bool {
    qualified && native && !direct
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures stale_turn_owner_rule(agent, writer, requested, epoch, exact)))]
pub fn stale_turn_owner_matches(agent: &str, writer: u64, requested: &str, epoch: u64) -> bool {
    agent == requested && writer == epoch
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures stale_turn_target_rule(runtime, sandbox, requested, expected_sandbox, exact)))]
pub fn stale_turn_target_matches(
    runtime: &str,
    sandbox: Option<&str>,
    requested: &str,
    expected_sandbox: &str,
) -> bool {
    runtime == requested && matches!(sandbox, Some(id) if id == expected_sandbox)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaleTurnReplyRoute {
    Read,
    Unsupported,
    Unconfirmed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures stale_turn_reply_rule(status, route)))]
pub fn stale_turn_reply_route(status: u16) -> StaleTurnReplyRoute {
    match status {
        200..=299 => StaleTurnReplyRoute::Read,
        404 | 501 => StaleTurnReplyRoute::Unsupported,
        _ => StaleTurnReplyRoute::Unconfirmed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures stale_turn_unwritten_request_rule(operation, stream, allowed)))]
pub fn stale_turn_unwritten_request_allowed(operation: &str, stream: Option<&str>) -> bool {
    digest(operation) && stream.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures stale_turn_unwritten_receipt_rule(checked_seal, receipt, operation, allowed)))]
pub fn stale_turn_unwritten_receipt_allowed(
    checked_seal: bool,
    receipt: &str,
    operation: &str,
) -> bool {
    checked_seal && receipt == operation
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures stale_turn_action_status_rule(stop, status, allowed)))]
pub fn stale_turn_action_status_allowed(stop: bool, status: u16) -> bool {
    if stop {
        status == 202
    } else {
        status == 200
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stale_turn_evidence_bound_rule(requested, cap, result)))]
pub fn stale_turn_evidence_bound(requested: usize, cap: usize) -> usize {
    requested.min(cap)
}
