//! Exact retained source and receiver-custody decisions for unpublished recovery.

use crate::reconciliation_direct_attempt_rules::DirectStoreFailure;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("unpublished_recovery_rules_spec.rs");

// Rule — Source inspection is authorized only for the original Sandbox, runtime, retained generation and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_source_binding_rule(runtime, expected_runtime, generation, expected_generation, boot, expected_boot, sandbox, expected_sandbox, result)))]
#[allow(clippy::too_many_arguments)]
pub fn recovery_source_binding(
    runtime: &str,
    expected_runtime: &str,
    generation: Option<u64>,
    expected_generation: u64,
    boot: Option<&str>,
    expected_boot: &str,
    sandbox: &str,
    expected_sandbox: &str,
) -> bool {
    runtime == expected_runtime
        && generation == Some(expected_generation)
        && boot == Some(expected_boot)
        && sandbox == expected_sandbox
}

// Rule — The observed provider runtime must still be running at the exact retained coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_source_observation_rule(runtime, expected_runtime, generation, expected_generation, sandbox, expected_sandbox, running, result)))]
pub fn recovery_source_observation(
    runtime: &str,
    expected_runtime: &str,
    generation: u64,
    expected_generation: u64,
    sandbox: &str,
    expected_sandbox: &str,
    running: bool,
) -> bool {
    crate::rules::same_runtime_identity(
        expected_sandbox,
        expected_runtime,
        expected_generation,
        sandbox,
        runtime,
        generation,
    ) && running
}

// Rule — Retained Home verification cannot substitute a different storage identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_source_home_rule(actual, expected, result)))]
pub fn recovery_source_home(actual: &str, expected: &str) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoverySourceStatus {
    Ready,
    BootMismatch,
    RestorePending,
}

// Rule — Changed boot refuses evidence before restoration state is considered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_source_status_rule(boot, original, restore_pending, result)))]
pub fn recovery_source_status(
    boot: &str,
    original: &str,
    restore_pending: bool,
) -> RecoverySourceStatus {
    if boot != original {
        RecoverySourceStatus::BootMismatch
    } else if restore_pending {
        RecoverySourceStatus::RestorePending
    } else {
        RecoverySourceStatus::Ready
    }
}

// Rule — Legacy unpublished recovery needs a full sixty seconds since the failed assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_recovery_age_rule(now, failed_at, result)))]
pub fn legacy_recovery_aged(now: u64, failed_at: u64) -> bool {
    now.saturating_sub(failed_at) >= 60
}

// Rule — With no admitted children, nonexecuting evidence must prove process absence and contain no histories.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures empty_recovery_evidence_rule(process_absent, histories, result)))]
pub fn empty_recovery_evidence(process_absent: bool, histories: usize) -> bool {
    process_absent && histories == 0
}

// Rule — Rebinding may extend the lease expiry while preserving the exact expected operation context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_context_current_rule(context_matches, original_expiry, bound_expiry, result)))]
pub fn receiver_context_current(
    context_matches: bool,
    original_expiry: i64,
    bound_expiry: i64,
) -> bool {
    context_matches && bound_expiry >= original_expiry
}

// Rule — A live server clock sample remains strictly before the durable lease expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_lease_live_rule(now, expiry, result)))]
pub fn receiver_lease_live(now: i64, expiry: i64) -> bool {
    now < expiry
}

// Rule — The local clock estimate may stand in for a server read only before both the expiry and the hard deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_custody_estimate_rule(sample, elapsed, expiry, deadline, result)))]
pub fn revive_custody_estimate(
    sample: i64,
    elapsed: i64,
    expiry: i64,
    deadline: i64,
) -> Option<i64> {
    let sum = sample as i128 + elapsed as i128;
    let now = if sum > i64::MAX as i128 {
        i64::MAX
    } else if sum < i64::MIN as i128 {
        i64::MIN
    } else {
        sum as i64
    };
    if now < expiry && now < deadline {
        Some(now)
    } else {
        None
    }
}

// Rule — Scope the diagnostic only to the Sandbox explicitly named by the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures recovery_diagnostic_matches_rule(scope, sandbox, matches)))]
pub fn recovery_diagnostic_matches(scope: Option<&str>, sandbox: &str) -> bool {
    scope == Some(sandbox)
}

// Rule — Associate the observed provider generation only with legacy unpublished recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(observed => ensures observe_legacy_recovery_generation_rule(legacy, generation, observed)))]
pub fn observe_legacy_recovery_generation(legacy: bool, generation: u64) -> Option<u64> {
    if legacy {
        Some(generation)
    } else {
        None
    }
}

// Rule — Nonexecuting evidence may be requested only when the admitted Agent set is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_without_agents_rule(agents, allowed)))]
pub fn recovery_without_agents(agents: usize) -> bool {
    agents == 0
}

// Rule — A selected live Agent must supply its original conversation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_conversation_id_rule(observed, result)))]
pub fn recovery_conversation_id(observed: Option<&str>) -> Result<&str, ()> {
    match observed {
        Some(id) => Ok(id),
        None => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryProofDiagnostic {
    Success,
    Unavailable,
    Ineligible,
}

// Rule — An unavailable proof retains its cause class, while a completed proof has no refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_proof_diagnostic_rule(failure, result)))]
pub fn recovery_proof_diagnostic(failure: Option<DirectStoreFailure>) -> RecoveryProofDiagnostic {
    match failure {
        None => RecoveryProofDiagnostic::Success,
        Some(DirectStoreFailure::Unavailable) => RecoveryProofDiagnostic::Unavailable,
        Some(_) => RecoveryProofDiagnostic::Ineligible,
    }
}
