//! Receipt custody checks before the numbered StopAgent publication transaction.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_settlement_spec.rs");

/// The original operation identity and the current writer's fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopAuthority<'a> {
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub origin_fence: u64,
    pub write_fence: u64,
    pub effect: &'a str,
    pub agent: &'a str,
}

/// Borrow the actual provenance and stopped-process observation from the response.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopEffect<'a> {
    pub sandbox: &'a str,
    pub workspace: Option<&'a str>,
    pub origin_fence: u64,
    pub authority_fence: u64,
    pub effect: &'a str,
    pub slot: &'a str,
    pub live_processes: u32,
}

/// Require the exact stopped slot under the current custody of the original operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_effect_matches_result(authority, observed, result)))]
pub fn stop_effect_matches(authority: StopAuthority<'_>, observed: StopEffect<'_>) -> bool {
    observed.sandbox == authority.sandbox
        && matches!(observed.workspace, Some(workspace) if workspace == authority.workspace)
        && observed.origin_fence == authority.origin_fence
        && observed.origin_fence != 0
        && observed.origin_fence <= authority.write_fence
        && observed.authority_fence == authority.write_fence
        && observed.effect == authority.effect
        && observed.slot == authority.agent
        && observed.live_processes == 0
}

/// Require the persisted runtime coordinates used to qualify a later replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_runtime_evidence_result(generation, boot, home, result)))]
pub fn stop_runtime_evidence_complete(generation: u64, boot: &str, home: &str) -> bool {
    generation > 0 && !boot.is_empty() && !home.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum StopWriteOverflow {
    Revision,
    OriginFence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct StopWriteGuard {
    pub revision: i64,
    pub admitted_fence: Option<i64>,
    pub kind: &'static str,
    pub phase: &'static str,
    pub expiry: &'static str,
    pub live_comparison: &'static str,
    pub clock: &'static str,
}

/// Bind the original execution and require the current writer's lease to be live.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_write_guard_result(revision, origin_fence, write_fence, result)))]
pub fn stop_write_guard(
    revision: u64,
    origin_fence: u64,
    write_fence: u64,
) -> Result<StopWriteGuard, StopWriteOverflow> {
    if revision > i64::MAX as u64 {
        return Err(StopWriteOverflow::Revision);
    }
    let admitted_fence = if origin_fence == write_fence {
        None
    } else if origin_fence > i64::MAX as u64 {
        return Err(StopWriteOverflow::OriginFence);
    } else {
        Some(origin_fence as i64)
    };
    Ok(StopWriteGuard {
        revision: revision as i64,
        admitted_fence,
        kind: "stop_agent",
        phase: "executing",
        expiry: "$op_lease.lease_until_ms",
        live_comparison: "$gt",
        clock: "$$NOW",
    })
}
