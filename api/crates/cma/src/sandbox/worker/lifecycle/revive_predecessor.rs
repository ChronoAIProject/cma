use super::super::support::retained_phase_b_error;
use super::{OperationContext, SandboxStoreError, SandboxWorker};
use crate::sandbox::worker::fenced_timeout::PhaseBError;
use cma_sandbox_ops::runtime_attachment::retained_runtime_request;
use cma_sandbox_ops::worker::lifecycle::revive::{
    stopped_predecessor_matches, RetainedSource, StoppedPredecessor,
};
use layer3_adapter::{RuntimeStatusRequest, RuntimeTransitionAction};

impl SandboxWorker {
    /// Qualify the stopped native predecessor before any Op 7 launch exists.
    /// Receiver-bound effects require their own fresh boot authority.
    pub(in crate::sandbox) async fn prove_stopped_without_revive_launch(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &OperationContext,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<layer3_adapter::RetainedStartupPolicyPredecessor>, PhaseBError> {
        let store_error = |error| match error {
            SandboxStoreError::Conflict | SandboxStoreError::NotFound => PhaseBError::CustodyLost,
            SandboxStoreError::RetainedRuntimeUnverified => PhaseBError::RetainedRuntimeUnverified,
            SandboxStoreError::Unavailable(_) => {
                PhaseBError::RetryAfter(std::time::Duration::from_secs(1))
            }
            _ => PhaseBError::Fatal,
        };
        let Some(admission) = store
            .read_revive_unlaunched_source(ctx)
            .await
            .map_err(store_error)?
        else {
            return Ok(None);
        };
        let binding = admission
            .retained_runtime_binding()
            .ok_or(PhaseBError::CustodyLost)?;
        let source = retained_runtime_request(&admission, binding, &self.config.deployment_id)
            .map_err(retained_phase_b_error)?;
        let Some(policy) = self.dependencies.adapter.retained_startup_policy() else {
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
                if !admission.is_runtime_loss_revive(&ctx.lease) || !current() {
                    return Ok(None);
                }
                let Some(original_boot) = binding.boot_id.as_ref() else {
                    return Ok(None);
                };
                let adapter = &self.dependencies.adapter;
                let key = ctx
                    .keys()
                    .supervisor_operation_key("revive.suspend_predecessor");
                let Ok(permit) = adapter
                    .prepare_runtime_transition(
                        &source,
                        key.as_str(),
                        RuntimeTransitionAction::Suspend,
                    )
                    .await
                else {
                    return Ok(None);
                };
                if permit.controller_uid != native.sandbox_uid {
                    return Ok(None);
                }
                let Ok(Some(inspected)) = adapter.inspect_runtime(&source).await else {
                    return Ok(None);
                };
                let Some(status) = inspected.status else {
                    return Ok(None);
                };
                if inspected.observation.handle != source.handle
                    || !inspected.observation.lifecycle.is_running()
                    || status.boot_id == *original_boot
                    || status
                        .validate_for(&RuntimeStatusRequest {
                            sandbox_id: admission.id.to_string(),
                            generation: source.generation,
                            home_identity: home.identity().map_err(retained_phase_b_error)?,
                        })
                        .is_err()
                    || store
                        .read_revive_unlaunched_source(ctx)
                        .await
                        .map_err(store_error)?
                        .as_ref()
                        != Some(&admission)
                    || !current()
                {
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
        let home_identity = if observed.uid == native.sandbox_uid {
            home.identity().ok()
        } else {
            None
        };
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
        ) || store
            .read_revive_unlaunched_source(ctx)
            .await
            .map_err(store_error)?
            .as_ref()
            != Some(&admission)
        {
            return Ok(None);
        }
        Ok(Some(observed))
    }
}
