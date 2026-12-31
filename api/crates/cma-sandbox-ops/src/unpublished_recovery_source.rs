//! Exact retained native/home checks, before and after provider history inspection.
use layer2_core::sandbox::Sandbox;
use layer3_adapter::recovery_diagnostics::{Observation, Reason, Stage};
use layer3_adapter::{AdapterError, RuntimeRecoveryInspectionRequest, SandboxAdapter};

use crate::unpublished_recovery_rules::{
    recovery_source_binding, recovery_source_home, recovery_source_observation,
    recovery_source_status, RecoverySourceStatus,
};

// formal: blocked — Async provider source verification with the original pre-history diagnostic stage | unpublished_recovery::source_verification_keeps_exact_read_order
pub async fn verify_source(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    source: &RuntimeRecoveryInspectionRequest,
    deployment: &str,
) -> layer3_adapter::Result<()> {
    verify_source_at(adapter, sandbox, source, deployment, Stage::NativeBefore).await
}

// formal: blocked — Async provider source verification with the post-history diagnostic stage | unpublished_recovery::source_verification_keeps_exact_read_order
pub async fn verify_source_after(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    source: &RuntimeRecoveryInspectionRequest,
    deployment: &str,
) -> layer3_adapter::Result<()> {
    verify_source_at(adapter, sandbox, source, deployment, Stage::NativeAfter).await
}

// formal: blocked — Await the provider source check and record the exact result once in the selected diagnostic stage | unpublished_recovery::source_verification_keeps_exact_read_order
async fn verify_source_at(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    source: &RuntimeRecoveryInspectionRequest,
    deployment: &str,
    stage: Stage,
) -> layer3_adapter::Result<()> {
    let mut observation = Observation::new(stage);
    match check(adapter, sandbox, source, deployment).await {
        Ok(()) => {
            observation.finish(Reason::Success);
            Ok(())
        }
        Err((reason, error)) => {
            observation.finish(reason);
            Err(error)
        }
    }
}

// formal: blocked — Async provider and Home ports, opaque legacy status validation; exact binding, Home identity, running observation and boot/refusal precedence use proved rules | unpublished_recovery::source_verification_keeps_exact_read_order
async fn check(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    source: &RuntimeRecoveryInspectionRequest,
    deployment: &str,
) -> Result<(), (Reason, AdapterError)> {
    let binding = sandbox
        .runtime
        .as_ref()
        .or(sandbox.lifecycle.suspended_runtime.as_deref())
        .ok_or_else(|| refusal(Reason::NativeChanged))?;
    if !recovery_source_binding(
        &binding.runtime_id,
        source.runtime.as_str(),
        binding.provision_generation,
        source.identity.generation,
        binding.boot_id.as_deref(),
        &source.boot_id,
        sandbox.id.as_str(),
        &source.identity.sandbox_id,
    ) {
        return Err(refusal(Reason::NativeChanged));
    }
    let attachment = sandbox
        .lifecycle
        .home
        .as_ref()
        .filter(|home| !home.released)
        .and_then(|home| home.attachment())
        .ok_or_else(|| refusal(Reason::NativeChanged))?;
    if !recovery_source_home(
        &attachment
            .identity()
            .map_err(|error| classified(error, Reason::HomeChanged))?,
        &source.identity.home_identity,
    ) {
        return Err(refusal(Reason::HomeChanged));
    }
    let volumes = adapter
        .home_volumes()
        .ok_or_else(|| refusal(Reason::NativeChanged))?;
    volumes
        .verify(&attachment)
        .await
        .map_err(|error| classified(error, Reason::HomeChanged))?;
    let request = crate::runtime_attachment::retained_runtime_request(sandbox, binding, deployment)
        .map_err(|error| classified(error, Reason::NativeChanged))?;
    let inspection = adapter
        .inspect_runtime(&request)
        .await
        .map_err(|error| classified(error, Reason::NativeChanged))?
        .ok_or_else(|| refusal(Reason::NativeChanged))?;
    if !recovery_source_observation(
        inspection.observation.handle.as_str(),
        source.runtime.as_str(),
        inspection.observation.generation,
        source.identity.generation,
        &inspection.observation.sandbox_id,
        &source.identity.sandbox_id,
        inspection.observation.lifecycle.is_running(),
    ) {
        return Err(refusal(Reason::NativeChanged));
    }
    let status = inspection
        .status
        .ok_or_else(|| refusal(Reason::NativeChanged))?;
    status
        .validate_for(&source.identity)
        .map_err(|error| classified(error.into(), Reason::NativeChanged))?;
    match recovery_source_status(&status.boot_id, &source.boot_id, status.restore_pending) {
        RecoverySourceStatus::Ready => (),
        RecoverySourceStatus::BootMismatch => return Err(refusal(Reason::BootMismatch)),
        RecoverySourceStatus::RestorePending => return Err(refusal(Reason::RestorePending)),
    }
    volumes
        .verify(&attachment)
        .await
        .map_err(|error| classified(error, Reason::HomeChanged))
}

// formal: blocked — Use the adapter error diagnostic classification and keep its original error | unpublished_recovery::source_verification_keeps_exact_read_order
fn classified(error: AdapterError, fallback: Reason) -> (Reason, AdapterError) {
    (Reason::adapter(&error, fallback), error)
}

// formal: blocked — Construct a rejected adapter error with its fixed refusal text | unpublished_recovery::source_verification_keeps_exact_read_order
fn refusal(reason: Reason) -> (Reason, AdapterError) {
    (
        reason,
        AdapterError::Rejected("retained recovery runtime or home authority changed".into()),
    )
}
