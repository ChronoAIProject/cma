use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus,
};

use super::super::SandboxWorker;
use super::support::RetainedEffectError;
use crate::sandbox::runtime_attachment::retained_runtime_request;

/// The durable dispatch and the outbound payload must name the same receiver.
pub(super) fn revive_receiver_identity(
    batch: &super::reopen_owned::RetainedReopenBatch,
    observed: &RuntimeStatus,
) -> Result<layer3_adapter::wire::v4::RuntimeIdentity, RetainedEffectError> {
    let identity = layer3_adapter::wire::v4::RuntimeIdentity {
        sandbox_id: observed.sandbox_id.clone(),
        generation: observed.generation,
        home_identity: observed.home_identity.clone(),
        boot_id: observed.boot_id.clone(),
    };
    if batch
        .request()
        .provenance
        .as_ref()
        .is_none_or(|provenance| provenance.runtime != identity)
    {
        return Err(AdapterError::Rejected(
            "Revive payload receiver differs from verified boot".into(),
        )
        .into());
    }
    Ok(identity)
}

impl SandboxWorker {
    /// Reconfirm the exact replacement boot immediately before sending the
    /// already durably admitted batch.
    pub(super) async fn send_confirmed_revive_batch(
        &self,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        runtime: &RuntimeHandle,
        receiver: &layer3_adapter::wire::v4::RuntimeIdentity,
        batch: super::reopen_owned::RetainedReopenBatch,
        dispatch: &super::conversations::RetainedReopenDispatch,
    ) -> Result<super::conversations::DispatchedRetainedReopen, RetainedEffectError> {
        use layer2_core::sandbox::store::SandboxStoreError;

        crate::sandbox::worker::with_confirmed_sandbox_receiver(
            ctx,
            runtime,
            receiver,
            batch.send(self.dependencies.adapter.as_ref(), runtime, dispatch),
        )
        .await
        .map_err(|error| match error {
            SandboxStoreError::Conflict | SandboxStoreError::NotFound => {
                RetainedEffectError::CustodyLost
            }
            SandboxStoreError::Unavailable(message) => AdapterError::Unavailable(message).into(),
            other => AdapterError::Rejected(other.to_string()).into(),
        })?
        .ok_or(RetainedEffectError::CustodyLost)?
        .map_err(RetainedEffectError::from)
    }

    /// Qualify the stopped native predecessor before any Op 7 launch exists.
    /// Receiver-bound effects require their own fresh boot authority.
    pub(in crate::sandbox) async fn prove_stopped_without_revive_launch(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
    ) -> Result<
        Option<layer3_adapter::RetainedStartupPolicyPredecessor>,
        crate::sandbox::worker::fenced_timeout::PhaseBError,
    > {
        use crate::sandbox::worker::fenced_timeout::PhaseBError;
        use layer2_core::sandbox::store::SandboxStoreError;

        let store_error = |error| match error {
            SandboxStoreError::Conflict | SandboxStoreError::NotFound => PhaseBError::CustodyLost,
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
            .map_err(super::support::retained_phase_b_error)?;
        let Some(policy) = self.dependencies.adapter.retained_startup_policy() else {
            return Ok(None);
        };
        let Some(home) = source.spec.home_volume.as_ref() else {
            return Ok(None);
        };
        let Some(native) = home.receipt.native_authority.as_ref() else {
            return Ok(None);
        };
        let Ok(observed) = policy.inspect_retained_startup_policy(&source).await else {
            return Ok(None);
        };
        if observed.uid != native.sandbox_uid
            || home.identity().ok().as_ref() != Some(&observed.home_identity)
            || observed.generation != source.generation
            || source.expected_image.as_ref() != Some(&observed.image)
            || observed.resource_version.is_empty()
            || store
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

    /// The dispatcher supplies the image and generation from the fenced
    /// admission document. Return the observed boot for the reopen batch.
    #[allow(dead_code, reason = "B1 wires the scoped Op 7 effects at cutover")]
    pub(crate) async fn resume_retained_sandbox(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        admitted_image: &str,
        generation: u64,
        funded_until: Option<u64>,
    ) -> std::result::Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
        if sandbox.status != SandboxStatus::Reviving
            || ctx.sandbox_id != sandbox.id
            || ctx.runtime_generation != generation
            || sandbox.runtime.is_some()
            || generation != sandbox.lifecycle.runtime_generation_high_water
        {
            return Err(RetainedEffectError::CustodyLost);
        }
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .filter(|binding| binding.runtime_version == admitted_image)
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained image changed".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained home is absent".into()))?;
        let lease = sandbox
            .in_flight_operation()
            .ok_or(RetainedEffectError::CustodyLost)?;
        sandbox
            .verify_revive_home(home, lease)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
        if admitted_image.is_empty() || generation <= home.source_generation {
            return Err(AdapterError::Rejected("Op 7 admission changed".into()).into());
        }

        let previous = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let mut successor = RuntimeProvisionRequest::new(
            generation,
            retained_revive_successor(sandbox, &previous, generation).spec,
        );
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(binding.runtime_version.as_str()),
            "Op 7 must launch the recorded image",
        );
        successor.funded_until = funded_until;
        let adapter = &self.dependencies.adapter;
        let permit = self
            .retained_transition_permit(
                store,
                ctx,
                sandbox,
                &previous,
                layer3_adapter::RuntimeTransitionAction::Resume,
                "revive.resume",
            )
            .await?;
        let handle = adapter
            .resume_runtime_with_permit(&previous, &successor, &permit)
            .await?;
        if handle != previous.handle {
            return Err(
                AdapterError::Rejected("Op 7 changed the retained runtime handle".into()).into(),
            );
        }
        let status = adapter.runtime_status(&handle).await?;
        status.validate_for(&layer3_adapter::RuntimeStatusRequest {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: home.home_identity.clone(),
        })?;
        if !status.installation_ready
            || status.restore_pending
            || binding.boot_id.as_ref() == Some(&status.boot_id)
        {
            return Err(AdapterError::Rejected(
                "Op 7 successor boot did not confirm the retained home".into(),
            )
            .into());
        }
        tracing::info!(
            sandbox_id = %sandbox.id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            generation,
            image = %admitted_image,
            boot_id = %status.boot_id,
            home_identity = %status.home_identity,
            deadline_at_ms = ctx.lease.deadline_at_ms,
            "Revive confirmed the retained image and successor boot"
        );
        Ok((handle, status))
    }

    pub(super) async fn retained_transition_permit(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        adoption: &layer3_adapter::RuntimeAdoptionRequest,
        action: layer3_adapter::RuntimeTransitionAction,
        effect: &str,
    ) -> std::result::Result<layer3_adapter::RuntimeTransitionPermit, RetainedEffectError> {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        let unavailable = |error: layer2_core::sandbox::store::SandboxStoreError| {
            AdapterError::Unavailable(error.to_string())
        };
        match store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                return Ok(permit);
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => {
                return Err(RetainedEffectError::CustodyLost);
            }
        }
        let key = ctx.keys().supervisor_operation_key(effect);
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(adoption, key.as_str(), action)
            .await?;
        match store
            .retained_transition_permit(ctx, sandbox, Some(&proposed))
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => Ok(permit),
            Confirmed::StaleFence | Confirmed::Superseded => Err(RetainedEffectError::CustodyLost),
            Confirmed::Applied(None) | Confirmed::Replayed(None) => Err(AdapterError::Rejected(
                "retained transition permit is absent after reservation".into(),
            )
            .into()),
        }
    }
}

pub(super) fn retained_revive_successor(
    sandbox: &Sandbox,
    source: &RuntimeAdoptionRequest,
    generation: u64,
) -> RuntimeAdoptionRequest {
    let mut successor = source.clone();
    successor.generation = generation;
    successor.spec.reaches = sandbox
        .credential
        .effective_reaches()
        .iter()
        .map(ToString::to_string)
        .collect();
    successor
}
