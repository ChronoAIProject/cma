//! Exact retained native/home checks, before and after provider history inspection.
use cma_operation_runner::fenced_timeout::image_update_rules::{
    image_native_inspection, image_native_source, image_native_status, stopped_home,
    ImageNativeStatus, PublishedBinding, ReopenBinding,
};
use layer2_core::sandbox::Sandbox;
use layer3_adapter::recovery_diagnostics::{Observation, Reason, Stage};
use layer3_adapter::{AdapterError, RuntimeRecoveryInspectionRequest, SandboxAdapter};

pub(crate) async fn verify_source(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    source: &RuntimeRecoveryInspectionRequest,
    deployment: &str,
) -> layer3_adapter::Result<()> {
    verify_source_at(adapter, sandbox, source, deployment, Stage::NativeBefore).await
}

// formal: blocked — Record the existing native stage and preserve its exact provider result. | Provider and diagnostics | The source check keeps both volume reads around the validated runtime observation. | sandbox::worker_tests::native_suspension_tests::pause_recovery_tests::unpublished_recovery_reopens_then_resumes_owner_pause_exactly_once
pub(super) async fn verify_source_at(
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

// formal: blocked — Require the exact retained process and Home before and after provider inspection. | Provider and Home validation | Use image_native_source, stopped_home, image_native_inspection and image_native_status on the original observations. | sandbox::worker_tests::native_suspension_tests::pause_recovery_tests::unpublished_recovery_reopens_then_resumes_owner_pause_exactly_once
async fn check(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    source: &RuntimeRecoveryInspectionRequest,
    deployment: &str,
) -> Result<(), (Reason, AdapterError)> {
    let binding = sandbox
        .retained_runtime_binding()
        .ok_or_else(|| refusal(Reason::NativeChanged))?;
    if !image_native_source(
        sandbox.id.as_str(),
        &source.identity.sandbox_id,
        PublishedBinding {
            runtime: &binding.runtime_id,
            generation: binding.provision_generation,
            boot: binding.boot_id.as_deref(),
            image: &binding.runtime_version,
            bound_at: &binding.bound_at,
        },
        ReopenBinding {
            runtime: source.runtime.as_str(),
            generation: source.identity.generation,
            boot: &source.boot_id,
        },
    ) {
        return Err(refusal(Reason::NativeChanged));
    }
    let attachment = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(|| refusal(Reason::NativeChanged))?;
    let home = attachment
        .identity()
        .map_err(|error| classified(error, Reason::HomeChanged))?;
    let attachment = stopped_home((attachment, &source.identity.home_identity), Some(&home))
        .ok_or_else(|| refusal(Reason::HomeChanged))?;
    let volumes = adapter
        .home_volumes()
        .ok_or_else(|| refusal(Reason::NativeChanged))?;
    volumes
        .verify(&attachment)
        .await
        .map_err(|error| classified(error, Reason::HomeChanged))?;
    let request =
        super::super::runtime_attachment::retained_runtime_request(sandbox, binding, deployment)
            .map_err(|error| classified(error, Reason::NativeChanged))?;
    let inspection = adapter
        .inspect_runtime(&request)
        .await
        .map_err(|error| classified(error, Reason::NativeChanged))?;
    let status = image_native_inspection(
        source.runtime.as_str(),
        &source.identity.sandbox_id,
        source.identity.generation,
        inspection.as_ref().map(|observed| (
            observed.observation.handle.as_str(),
            observed.observation.sandbox_id.as_str(),
            observed.observation.generation,
            observed.observation.lifecycle.is_running(),
            observed.status.as_ref(),
        )),
    ).ok_or_else(|| refusal(Reason::NativeChanged))?;
    status
        .validate_for(&source.identity)
        .map_err(|error| classified(error.into(), Reason::NativeChanged))?;
    match image_native_status(&source.boot_id, &status.boot_id, status.restore_pending) {
        ImageNativeStatus::WrongBoot => return Err(refusal(Reason::BootMismatch)),
        ImageNativeStatus::Restoring => return Err(refusal(Reason::RestorePending)),
        ImageNativeStatus::VerifyHome => (),
    }
    volumes
        .verify(&attachment)
        .await
        .map_err(|error| classified(error, Reason::HomeChanged))
}

fn classified(error: AdapterError, fallback: Reason) -> (Reason, AdapterError) {
    (Reason::adapter(&error, fallback), error)
}

fn refusal(reason: Reason) -> (Reason, AdapterError) {
    (
        reason,
        AdapterError::Rejected("retained recovery runtime or home authority changed".into()),
    )
}
