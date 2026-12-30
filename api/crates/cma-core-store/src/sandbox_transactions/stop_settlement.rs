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
