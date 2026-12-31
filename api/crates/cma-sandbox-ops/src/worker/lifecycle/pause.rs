//! Prepare retained Pause publication from its admitted preimage and confirmed suspension.

use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxStatus, SandboxStoreError};

use super::pause_rules::{
    cancelled_pause_allowed, pause_publication_allowed, CancelledPauseTarget, PauseBinding,
};

/// Prepare the paused aggregate from the durable preimage and the original
/// binding and home supplied by the caller's confirmed suspension receipt.
// formal: blocked — Apply the suspension to the exact durable preimage. | layer2_core::Sandbox lifecycle mutation and RFC3339 parsing | The legacy aggregate checks its in-flight lease and performs the complete domain transition after pause_publication_allowed checks publication eligibility. | worker_lifecycle::retained_pause_publication_binds_receipt_and_preserves_the_home
pub fn prepare_pause_publication(
    current: &Sandbox,
    receipt_runtime: &RuntimeBinding,
    receipt_home: &str,
    at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    if !pause_publication_allowed(
        current.status == SandboxStatus::Pausing,
        current.runtime.as_ref().map(pause_binding),
        pause_binding(receipt_runtime),
        current
            .retained_home_recovery()
            .map(|home| home.home_identity.as_str()),
        receipt_home,
    ) || layer2_core::seconds_from_rfc3339(at).is_none()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let lease = current
        .in_flight_operation()
        .ok_or(SandboxStoreError::Conflict)?;
    let mut next = current.clone();
    next.complete_lifecycle_runtime_suspension(&lease.owner_member, lease.op_fence, at.to_owned())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(next)
}

// formal: blocked — Project the original fields of a legacy runtime binding. | layer2_core::RuntimeBinding and String::as_str | Exhaustive destructuring binds every stored field, and String borrows preserve the input fields for pause_publication_allowed. | worker_lifecycle::retained_pause_publication_binds_receipt_and_preserves_the_home
fn pause_binding(binding: &RuntimeBinding) -> PauseBinding<'_> {
    let RuntimeBinding {
        runtime_id,
        runtime_version,
        boot_id,
        provision_generation,
        bound_at,
    } = binding;
    PauseBinding {
        runtime_id,
        runtime_version,
        boot_id: boot_id.as_deref(),
        generation: *provision_generation,
        bound_at,
    }
}

// formal: blocked — Restore Active from the exact admitted Pause cancellation target. | layer2_core::Sandbox lifecycle mutation and RFC3339 parsing | cancelled_pause_allowed checks the observed binding and retained home before the legacy aggregate transition and validation. | worker_lifecycle::retained_pause_cancellation_preserves_the_original_runtime_and_home
pub fn cancelled_snapshot(
    current: &Sandbox,
    target: CancelledPauseTarget<'_>,
    at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    let original = current
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let observed = super::pause_rules::CancelledPauseObservation {
        sandbox_id: current.id.as_str(),
        pausing: current.status == SandboxStatus::Pausing,
        runtime_id: &original.runtime_id,
        boot_id: original.boot_id.as_deref(),
        generation: original.provision_generation,
        home_identity: current
            .retained_home_recovery()
            .map(|home| home.home_identity.as_str()),
    };
    if !cancelled_pause_allowed(observed, target) || layer2_core::seconds_from_rfc3339(at).is_none()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut next = current.clone();
    next.lifecycle.home_recovery = None;
    next.lifecycle.paused_notice = None;
    next.transition(SandboxStatus::Active, at.to_owned(), None)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    next.validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(next)
}
