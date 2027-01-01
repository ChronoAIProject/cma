//! Observe the exact stopped predecessor of a retained Revive.

use std::{future::Future, time::Duration};

use cma_operation_runner::fenced_timeout::{OperationContext, PhaseBError};
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::{
    RetainedStartupPolicyPredecessor, RuntimeStatusRequest, RuntimeTransitionAction, SandboxAdapter,
};

use crate::runtime_attachment::retained_runtime_request;

use super::revive::{
    observe_predecessor_store_error, predecessor_controller_matches, predecessor_current_boot,
    predecessor_replacement_boot, stopped_predecessor_matches, RetainedSource, StoppedPredecessor,
};
use super::support::retained_phase_b_error;

type PredecessorError = PhaseBError<Duration, tokio::time::Instant>;

// formal: blocked — Qualify the admitted runtime and preserve the exact provider and Store read order. | SandboxAdapter, RuntimeStatus validation, Domain runtime-loss identity and Store futures | predecessor_controller_matches, predecessor_current_boot, predecessor_replacement_boot and stopped_predecessor_matches | revive_predecessor::stopped_revive_predecessor_keeps_original_custody_and_provider_order
pub async fn prove_stopped_without_revive_launch<Read>(
    adapter: &dyn SandboxAdapter,
    deployment: &str,
    ctx: &OperationContext,
    current: impl Fn() -> bool,
    read: impl Fn() -> Read,
) -> Result<Option<RetainedStartupPolicyPredecessor>, PredecessorError>
where
    Read: Future<Output = Result<Option<Sandbox>, SandboxStoreError>>,
{
    let Some(admission) = read().await.map_err(observe_predecessor_store_error)? else {
        return Ok(None);
    };
    let binding = admission
        .retained_runtime_binding()
        .ok_or(PhaseBError::CustodyLost)?;
    let source = retained_runtime_request(&admission, binding, deployment)
        .map_err(retained_phase_b_error)?;
    let Some(policy) = adapter.retained_startup_policy() else {
        return Ok(None);
    };
    let Some(home) = source.spec.home_volume.as_ref() else {
        return Ok(None);
    };
    let Some(native) = home.receipt.native_authority.as_ref() else {
        return Ok(None);
    };
    let observed = match policy.inspect_retained_startup_policy(&source).await {
        Ok(stopped) => stopped,
        Err(_) => {
            if !admission.is_runtime_loss_revive(&ctx.lease) {
                return Ok(None);
            }
            let Some(original_boot) =
                predecessor_current_boot(current(), binding.boot_id.as_deref())
            else {
                return Ok(None);
            };
            let key = ctx
                .keys()
                .supervisor_operation_key("revive.suspend_predecessor");
            let Ok(permit) = adapter
                .prepare_runtime_transition(&source, key.as_str(), RuntimeTransitionAction::Suspend)
                .await
            else {
                return Ok(None);
            };
            if !predecessor_controller_matches(&native.sandbox_uid, &permit.controller_uid) {
                return Ok(None);
            }
            let Ok(Some(inspected)) = adapter.inspect_runtime(&source).await else {
                return Ok(None);
            };
            let Some(status) = inspected.status else {
                return Ok(None);
            };
            if !predecessor_replacement_boot(
                source.handle.as_str(),
                original_boot,
                inspected.observation.handle.as_str(),
                &status.boot_id,
                inspected.observation.lifecycle.is_running(),
            ) {
                return Ok(None);
            }
            let status_request = RuntimeStatusRequest {
                sandbox_id: admission.id.to_string(),
                generation: source.generation,
                home_identity: home.identity().map_err(retained_phase_b_error)?,
            };
            if status.validate_for(&status_request).is_err() {
                return Ok(None);
            }
            if !predecessor_source_current(&admission, read()).await? {
                return Ok(None);
            }
            if !current() {
                return Ok(None);
            }
            // The UID and resource version were frozen while Running. A late
            // patch cannot stop a successor: Resume changes the member revision.
            adapter
                .suspend_runtime_with_permit(&source, &permit)
                .await
                .map_err(retained_phase_b_error)?;
            adapter
                .verify_suspended_runtime(&source)
                .await
                .map_err(retained_phase_b_error)?;
            policy
                .inspect_retained_startup_policy(&source)
                .await
                .map_err(retained_phase_b_error)?
        }
    };
    if !predecessor_controller_matches(&native.sandbox_uid, &observed.uid) {
        return Ok(None);
    }
    let home_identity = home.identity().ok();
    if !stopped_predecessor_matches(
        RetainedSource {
            uid: &native.sandbox_uid,
            home_identity: home_identity.as_deref(),
            generation: source.generation,
            image: source.expected_image.as_deref(),
        },
        StoppedPredecessor {
            uid: &observed.uid,
            home_identity: &observed.home_identity,
            generation: observed.generation,
            image: &observed.image,
            resource_version: &observed.resource_version,
        },
    ) {
        return Ok(None);
    }
    if predecessor_source_current(&admission, read()).await? {
        Ok(Some(observed))
    } else {
        Ok(None)
    }
}

// formal: blocked — Compare the entire observed Sandbox, including the original lease, after the Store read. | Layer 2 Sandbox equality and Store future | observe_predecessor_store_error | revive_predecessor::stopped_revive_predecessor_keeps_original_custody_and_provider_order
async fn predecessor_source_current(
    admission: &Sandbox,
    read: impl Future<Output = Result<Option<Sandbox>, SandboxStoreError>>,
) -> Result<bool, PredecessorError> {
    let observed = read.await.map_err(observe_predecessor_store_error)?;
    Ok(observed.as_ref() == Some(admission))
}
