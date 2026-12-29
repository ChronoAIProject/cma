//! Prepare retained Pause publication from its admitted preimage and confirmed suspension.

use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxStatus, SandboxStoreError};

use super::pause_rules::{
    cancelled_pause_allowed, pause_publication_allowed, CancelledPauseTarget, PauseBinding,
};

/// The original runtime and home named by the provider's suspension result.
pub struct RetainedPauseReceipt {
    runtime: RuntimeBinding,
    home_identity: String,
}

impl RetainedPauseReceipt {
    // formal: no decision — Carry the original runtime binding and home identity unchanged.
    pub fn new(runtime: RuntimeBinding, home_identity: String) -> Self {
        Self {
            runtime,
            home_identity,
        }
    }

    // formal: no decision — Borrow the original binding for the receipt encoding.
    pub fn runtime(&self) -> &RuntimeBinding {
        &self.runtime
    }

    // formal: no decision — Borrow the original home identity for the receipt encoding.
    pub fn home_identity(&self) -> &str {
        self.home_identity.as_str()
    }

    /// Prepare the paused aggregate from newly checked durable state and the
    /// exact provider suspension receipt. The caller publishes it under Op 6.
    // formal: blocked — Apply the suspension to the exact durable preimage. | layer2_core::Sandbox lifecycle mutation and RFC3339 parsing | The legacy aggregate checks its in-flight lease and performs the complete domain transition after pause_publication_allowed checks publication eligibility. | worker_lifecycle::retained_pause_publication_binds_receipt_and_preserves_the_home
    pub fn prepare_publication(
        self,
        current: &Sandbox,
        at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        if !pause_publication_allowed(
            current.status == SandboxStatus::Pausing,
            current.runtime.as_ref().map(pause_binding),
            pause_binding(&self.runtime),
            current
                .retained_home_recovery()
                .map(|home| home.home_identity.as_str()),
            &self.home_identity,
        ) || layer2_core::seconds_from_rfc3339(at).is_none()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let lease = current
            .in_flight_operation()
            .ok_or(SandboxStoreError::Conflict)?;
        let mut next = current.clone();
        next.complete_lifecycle_runtime_suspension(
            &lease.owner_member,
            lease.op_fence,
            at.to_owned(),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(next)
    }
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
