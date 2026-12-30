//! Qualification and retry timing for unfinished native Create work.
use super::retry_rules;
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    Sandbox, SandboxHome,
};

// formal: blocked — Legacy lifecycle, Home and credential projections; the exact cold Create admission is proved before Home validation | retry_worker::initial_native_home_rule
pub fn initial_native_home(sandbox: &Sandbox) -> Option<&SandboxHome> {
    let home = sandbox.lifecycle.home.as_deref()?;
    let admitted = retry_rules::initial_native_home(retry_rules::InitialNativeHome {
        provisioning_execution: sandbox.in_flight_operation().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::ProvisionSandbox && lease.phase == OpExecPhase::Executing
        }),
        runtime: sandbox.runtime.is_some(),
        suspended: sandbox.lifecycle.suspended_runtime.is_some(),
        retirement: sandbox.lifecycle.retirement_archive.is_some(),
        interruption: sandbox.lifecycle.interruption.is_some(),
        home_recovery: sandbox.lifecycle.home_recovery.is_some(),
        unpublished_recovery: sandbox.lifecycle.unpublished_recovery.is_some(),
        runtime_update: sandbox.lifecycle.runtime_update.is_some(),
        runtime_high_water: sandbox.lifecycle.runtime_generation_high_water,
        credential_generation: sandbox.credential.key_generation,
        credential_delivered: sandbox.credential.delivered,
        credential_pending: sandbox.credential.pending.is_some(),
        credential_current: sandbox.credential.current.is_some(),
        retained_native_claim: home.retained_native_claim().is_some(),
        native_vct: home.request.policy.is_native_vct(),
    });
    (admitted && home.validate(&sandbox.id).is_ok()).then_some(home)
}

// formal: core — Project enabled cold Create, attempt and the admitted machine flag | worker::retry_rules::initial_native_class
pub fn initial_native_retry_class(
    sandbox: &Sandbox,
    enabled: bool,
    attempt: u32,
) -> Option<&'static str> {
    let home = enabled && attempt < 5 && initial_native_home(sandbox).is_some();
    let machine = sandbox
        .profile
        .content
        .environment_variables
        .iter()
        .any(|entry| entry.name == "CMA_MACHINE_INCLUDED" && entry.value == "1");
    retry_rules::initial_native_class(enabled, attempt, home, machine)
}

// formal: blocked — Read the retained legacy Home and assigned claim; proved exact recheck admission over those facts | retry_worker::initial_home_recheck_rule
pub fn initial_home_recheck_enabled(
    sandbox: &Sandbox,
    enabled: bool,
    native_retry_enabled: bool,
    attempt: u32,
) -> bool {
    let retry =
        enabled && initial_native_retry_class(sandbox, native_retry_enabled, attempt).is_some();
    sandbox.lifecycle.home.as_ref().is_some_and(|home| {
        retry_rules::initial_home_recheck(
            enabled,
            retry,
            home.receipt.is_none(),
            home.native_pool
                .as_ref()
                .and_then(|pool| pool.claim.as_ref())
                .is_some_and(|claim| claim.sandbox_name.is_some()),
        )
    })
}
