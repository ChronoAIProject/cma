//! Applicability of retained Pause publication and cancellation on collected facts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_rules_spec.rs");

/// The complete stored runtime identity used to bind a suspension receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseBinding<'a> {
    pub runtime_id: &'a str,
    pub runtime_version: &'a str,
    pub boot_id: Option<&'a str>,
    pub generation: Option<u64>,
    pub bound_at: &'a str,
}

// Rule — CLAUDE.md §5, The database is the only authority. Publish only from the Pausing preimage bound to the original runtime and retained home.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures pause_publication_rule(pausing, current, receipt, current_home, receipt_home, allowed)))]
pub fn pause_publication_allowed(
    pausing: bool,
    current: Option<PauseBinding<'_>>,
    receipt: PauseBinding<'_>,
    current_home: Option<&str>,
    receipt_home: &str,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    pausing
        && current.runtime_id == receipt.runtime_id
        && current.runtime_version == receipt.runtime_version
        && current.boot_id == receipt.boot_id
        && current.generation == receipt.generation
        && current.bound_at == receipt.bound_at
        && current_home == Some(receipt_home)
}

/// The immutable target under the original Pause operation's fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CancelledPauseTarget<'a> {
    pub sandbox_id: &'a str,
    pub runtime_id: &'a str,
    pub boot_id: &'a str,
    pub generation: u64,
    pub home_identity: &'a str,
}

/// Evidence projected from the original aggregate before restoring Active.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CancelledPauseObservation<'a> {
    pub sandbox_id: &'a str,
    pub pausing: bool,
    pub runtime_id: &'a str,
    pub boot_id: Option<&'a str>,
    pub generation: Option<u64>,
    pub home_identity: Option<&'a str>,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Restore Active only when every original retained identity still agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures cancelled_pause_rule(observed, target, allowed)))]
pub fn cancelled_pause_allowed(
    observed: CancelledPauseObservation<'_>,
    target: CancelledPauseTarget<'_>,
) -> bool {
    observed.sandbox_id == target.sandbox_id
        && observed.pausing
        && observed.runtime_id == target.runtime_id
        && observed.boot_id == Some(target.boot_id)
        && observed.generation == Some(target.generation)
        && observed.home_identity == Some(target.home_identity)
}

// Rule — CLAUDE.md §5, The database is the only authority. A Pause effect requires the same Sandbox and the admitted Pause phase before touching its runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures pause_authority_rule(sandbox_resource, claim_id, observed_id, pause_operation, expected_phase, pausing, allowed)))]
pub fn pause_authority_matches(
    sandbox_resource: bool,
    claim_id: &str,
    observed_id: &str,
    pause_operation: bool,
    expected_phase: bool,
    pausing: bool,
) -> bool {
    sandbox_resource && claim_id == observed_id && pause_operation && expected_phase && pausing
}
