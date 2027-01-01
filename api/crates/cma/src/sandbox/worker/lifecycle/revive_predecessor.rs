use super::super::support::retained_phase_b_error;
use super::*;
use cma_operation_runner::fenced_timeout::revive_rules::{
    revive_predecessor_controller_matches, revive_predecessor_custody, revive_predecessor_inspection,
    revive_predecessor_reservation_boot, revive_stopped_predecessor_matches,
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
                let Some(original_boot) = revive_predecessor_reservation_boot(
                    ctx.lease.op_kind,
                    admission.id.as_str().as_bytes(),
                    ctx.lease.op_id.as_bytes(),
                    admission.revision,
                    binding.boot_id.as_deref(),
                    current,
                ) else {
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
                if !revive_predecessor_controller_matches(&permit.controller_uid, &native.sandbox_uid) {
                    return Ok(None);
                }
                let Ok(Some(inspected)) = adapter.inspect_runtime(&source).await else {
                    return Ok(None);
                };
                let Some(status) = inspected.status else {
                    return Ok(None);
                };
                if !revive_predecessor_inspection(
                    source.handle.as_str(),
                    inspected.observation.handle.as_str(),
                    &inspected.observation.lifecycle,
                    original_boot,
                    &status.boot_id,
                ) {
                    return Ok(None);
                }
                if status
                    .validate_for(&RuntimeStatusRequest {
                        sandbox_id: admission.id.to_string(),
                        generation: source.generation,
                        home_identity: home.identity().map_err(retained_phase_b_error)?,
                    })
                    .is_err()
                {
                    return Ok(None);
                }
                let reread = store
                    .read_revive_unlaunched_source(ctx)
                    .await
                    .map_err(store_error)?;
                if !revive_predecessor_custody(
                    &admission,
                    reread.as_ref(),
                    |expected, stored| expected == stored,
                    current,
                ) {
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
        let home_identity = home.identity().ok();
        if !revive_stopped_predecessor_matches(
            (&native.sandbox_uid, &observed.uid),
            (home_identity.as_deref(), &observed.home_identity),
            (source.generation, observed.generation),
            (source.expected_image.as_deref(), &observed.image),
            &observed.resource_version,
        ) {
            return Ok(None);
        }
        let reread = store
            .read_revive_unlaunched_source(ctx)
            .await
            .map_err(store_error)?;
        if !revive_predecessor_custody(
            &admission,
            reread.as_ref(),
            |expected, stored| stored == expected,
            || true,
        ) {
            return Ok(None);
        }
        Ok(Some(observed))
    }
}
