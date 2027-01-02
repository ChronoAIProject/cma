//! Validate the retained observations recorded by Sandbox runtime operations.

use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;
#[cfg(verus_keep_ghost)]
include!("runtime_history_rules_spec.rs");

/// Rule — An interruption records a readable detection time and a positive memory limit.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures interruption_record_rule(detected, memory_limit_mib, valid)))]
pub fn interruption_record_valid(detected: Option<u64>, memory_limit_mib: u32) -> bool {
    detected.is_some() && memory_limit_mib != 0
}

/// Rule — A retained provider version has at least one byte, at most 512 bytes, and no control character.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_resource_version_rule(version, valid)))]
pub fn retained_resource_version_valid(version: &str) -> bool {
    !version.is_empty()
        && version.as_bytes().len() <= 512
        && !version.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == cma_sandbox_domain::home_recovery::control_character(scalar)))]
            |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
        )
}

/// Rule — Either terminal timestamp settles an update request.
#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures runtime_update_terminal_rule(completed, failed, terminal)))]
pub fn runtime_update_terminal(completed: Option<&str>, failed: Option<&str>) -> bool {
    completed.is_some() || failed.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacySettledUpdate {
    pub rollback_settled: bool,
    pub status: SandboxStatus,
    pub has_operation: bool,
    pub started: bool,
    pub has_failure: bool,
    pub has_retained_transition: bool,
}

/// Rule — The legacy rollback marker settles only a started failure on an idle Active or Paused Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures legacy_settled_update_rule(facts, settled)))]
pub fn legacy_settled_update(facts: LegacySettledUpdate) -> bool {
    facts.rollback_settled
        && matches!(facts.status, SandboxStatus::Active | SandboxStatus::Paused)
        && !facts.has_operation
        && facts.started
        && facts.has_failure
        && !facts.has_retained_transition
}

/// Rule — Failed allocation evidence must name an originating Revive fence still in execution.
#[cfg_attr(verus_keep_ghost, verus_spec(candidate => ensures failed_revive_candidate_rule(kind, phase, originating_fence, candidate)))]
pub fn failed_revive_candidate(
    kind: MajorOpKind,
    phase: OpExecPhase,
    originating_fence: u64,
) -> bool {
    matches!(kind, MajorOpKind::ReviveSandbox)
        && matches!(phase, OpExecPhase::Executing)
        && originating_fence != 0
}

/// Rule — The original deadline equals the interruption time plus the operation budget in signed milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures failed_revive_deadline_rule(detected_seconds, budget_ms, deadline_ms, matches)))]
pub fn failed_revive_deadline_matches(
    detected_seconds: Option<u64>,
    budget_ms: u128,
    deadline_ms: i64,
) -> bool {
    let Some(seconds) = detected_seconds else {
        return false;
    };
    if seconds > (i64::MAX / 1_000) as u64 || budget_ms > i64::MAX as u128 {
        return false;
    }
    let detected_ms = seconds as i64 * 1_000;
    matches!(detected_ms.checked_add(budget_ms as i64), Some(value) if value == deadline_ms)
}
