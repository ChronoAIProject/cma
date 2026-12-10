use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus,
};

use super::super::fenced_timeout::{OperationContext, PhaseBError};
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
        ctx: &OperationContext,
        runtime: &RuntimeHandle,
        receiver: &layer3_adapter::wire::v4::RuntimeIdentity,
        batch: super::reopen_owned::RetainedReopenBatch,
        dispatch: &super::conversations::RetainedReopenDispatch,
    ) -> Result<super::conversations::DispatchedRetainedReopen, RetainedEffectError> {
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
        ctx: &OperationContext,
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
        // Fresh unlaunched claims already proved both permit and dispatch absent
        // in Mongo during `prove_stopped_without_revive_launch`.
        let unlaunched_fresh = crate::sandbox::worker::revive_resume_replay_permit(ctx)
            .map_err(super::support::retained_scope_error)?
            .is_none()
            && crate::sandbox::worker::stopped_sandbox_provider(ctx)
                .map_err(super::support::retained_scope_error)?
                .is_some();
        let dispatched = if unlaunched_fresh {
            None
        } else {
            store
                .read_revive_receiver_dispatch(ctx)
                .await
                .map_err(super::support::retained_store_error)?
        };
        let handle = if let Some(dispatch) = &dispatched {
            // The replacement boot already exists. Reconfirm it below
            // without issuing a second provider mutation.
            RuntimeHandle(dispatch.runtime_id.clone())
        } else {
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
            require_provider_placement(ctx)?;
            adapter
                .resume_runtime_with_permit(&previous, &successor, &permit)
                .await?
        };
        if handle != previous.handle {
            return Err(
                AdapterError::Rejected("Op 7 changed the retained runtime handle".into()).into(),
            );
        }
        let status = match adapter.runtime_status(&handle).await {
            Ok(status) => status,
            Err(AdapterError::Unavailable(msg))
                if dispatched.is_some() && msg.starts_with("unknown runtime ") =>
            {
                let adoption = retained_revive_successor(sandbox, &previous, generation);
                match adapter.inspect_runtime(&adoption).await? {
                    Some(inspected)
                        if inspected.observation.handle == handle
                            && inspected.observation.lifecycle.is_running() =>
                    {
                        match inspected.status {
                            Some(status) => status,
                            None => adapter.runtime_status(&handle).await?,
                        }
                    }
                    _ => return Err(AdapterError::Unavailable(msg).into()),
                }
            }
            Err(error) => return Err(error.into()),
        };
        status.validate_for(&layer3_adapter::RuntimeStatusRequest {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: home.home_identity.clone(),
        })?;
        if !status.installation_ready
            || status.restore_pending
            || binding.boot_id.as_ref() == Some(&status.boot_id)
            || dispatched
                .as_ref()
                .is_some_and(|dispatch| dispatch.boot_id != status.boot_id)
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
        use crate::sandbox::worker::{
            fenced_timeout::Confirmed, pause_suspend_replay_permit, revive_resume_replay_permit,
            stopped_sandbox_provider,
        };
        use layer3_adapter::RuntimeTransitionAction;

        require_provider_placement(ctx)?;
        let scoped_replay = match action {
            RuntimeTransitionAction::Resume => revive_resume_replay_permit(ctx),
            RuntimeTransitionAction::Suspend => pause_suspend_replay_permit(ctx),
        }
        .map_err(super::support::retained_scope_error)?;
        let stopped = if action == RuntimeTransitionAction::Resume && scoped_replay.is_none() {
            Some(
                stopped_sandbox_provider(ctx)
                    .map_err(super::support::retained_scope_error)?
                    .ok_or(RetainedEffectError::CustodyLost)?,
            )
        } else {
            None
        };

        // Fresh attempts already proved no prior transition permit in Mongo;
        // the fenced reservation below rejects any unexpected pre-existing permit.
        if let Some(expected_replay) = &scoped_replay {
            return match store
                .retained_transition_permit(ctx, sandbox, None)
                .await
                .map_err(super::support::retained_store_error)?
            {
                Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit))
                    if permit == *expected_replay =>
                {
                    Ok(permit)
                }
                _ => Err(RetainedEffectError::CustodyLost),
            };
        }
        let key = ctx.keys().supervisor_operation_key(effect);
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(adoption, key.as_str(), action)
            .await?;
        if let Some(stopped) = &stopped {
            if proposed.controller_uid != stopped.uid
                || proposed.resource_version != stopped.resource_version
            {
                return Err(AdapterError::Rejected(
                    "Op 7 retained provider revision changed before Resume admission".into(),
                )
                .into());
            }
        }
        require_provider_placement(ctx)?;
        match store
            .retained_transition_permit(ctx, sandbox, Some(&proposed))
            .await
            .map_err(super::support::retained_store_error)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit))
                if permit == proposed =>
            {
                Ok(permit)
            }
            Confirmed::StaleFence
            | Confirmed::Superseded
            | Confirmed::Applied(Some(_))
            | Confirmed::Replayed(Some(_)) => Err(RetainedEffectError::CustodyLost),
            Confirmed::Applied(None) | Confirmed::Replayed(None) => Err(AdapterError::Rejected(
                "retained transition permit is absent after reservation".into(),
            )
            .into()),
        }
    }
}

pub(super) fn require_provider_placement(
    ctx: &OperationContext,
) -> Result<(), RetainedEffectError> {
    crate::sandbox::worker::require_sandbox_provider_placement(ctx)
        .map_err(super::support::retained_scope_error)
}

/// Rollback confirmation reports a withdrawn claim as an absent proof.
pub(super) fn rollback_provider_placement(ctx: &OperationContext) -> layer3_adapter::Result<bool> {
    rollback_scope_result(
        crate::sandbox::worker::require_sandbox_provider_placement(ctx).map(|()| true),
    )
}

pub(super) fn provider_replay_authorized(
    ctx: &OperationContext,
    permit: &layer3_adapter::RuntimeTransitionPermit,
) -> layer3_adapter::Result<bool> {
    use crate::sandbox::worker::{pause_suspend_replay_permit, revive_resume_replay_permit};
    let scoped = match permit.action {
        layer3_adapter::RuntimeTransitionAction::Suspend => pause_suspend_replay_permit(ctx),
        layer3_adapter::RuntimeTransitionAction::Resume => revive_resume_replay_permit(ctx),
    };
    if !rollback_scope_result(scoped.map(|scoped| scoped.as_ref() == Some(permit)))? {
        return Ok(false);
    }
    rollback_provider_placement(ctx)
}

fn rollback_scope_result(result: Result<bool, PhaseBError>) -> layer3_adapter::Result<bool> {
    match result {
        Ok(valid) => Ok(valid),
        Err(PhaseBError::CustodyLost) => Ok(false),
        Err(PhaseBError::RetryAfter(_) | PhaseBError::RetryNativeHomeAt { .. }) => Err(
            AdapterError::Unavailable("retained provider scope temporarily unavailable".into()),
        ),
        Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => Err(
            AdapterError::Rejected("retained provider scope refused".into()),
        ),
        Err(PhaseBError::RetainedRuntimeUnverified) => Err(AdapterError::Rejected(
            SandboxStoreError::RetainedRuntimeUnverified.to_string(),
        )),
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

impl SandboxWorker {
    pub(in crate::sandbox) async fn qualify_retained_receiver(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<OperationContext, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
        use crate::store::receiver_incarnation::ReceiverIncarnationTarget;
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
        use layer2_core::sandbox::store::SandboxStore;

        if !matches!(
            ctx.lease.op_kind,
            MajorOpKind::ReviveSandbox
                | MajorOpKind::PauseSandbox
                | MajorOpKind::UpdateSandboxImage
        ) {
            return Ok(ctx.clone());
        }
        // A predecessor may have admitted this operation before the wire changed.
        // Qualify the source before any provider action, including starting a Pod.
        let sandbox = store
            .get_sandbox(&ctx.sandbox_id)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        sandbox.require_sandbox_epoch_receiver()?;
        if ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::Executing
            || !matches!(ctx.quiescence_target, QuiescenceTarget::Allocation { .. })
        {
            return Ok(ctx.clone());
        }
        let Some(receipt) = store.retained_reopen_receipt(&ctx.sandbox_id).await? else {
            return Ok(ctx.clone());
        };
        if receipt.accepted.operation_id != ctx.lease.op_id
            || receipt.proof.expected_runtime.boot_id.as_deref()
                == Some(&receipt.proof.observed_boot)
        {
            return Ok(ctx.clone());
        }
        let binding = sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let expected = &receipt.proof;
        if binding.runtime_id != expected.expected_runtime.runtime_id
            || binding.provision_generation != Some(ctx.runtime_generation)
            || binding.boot_id.as_deref() != Some(expected.observed_boot.as_str())
        {
            return Err(SandboxStoreError::Conflict);
        }
        let reservation = store
            .reserve_receiver_incarnation(
                ctx,
                ReceiverIncarnationTarget {
                    revision: sandbox.revision,
                    runtime_id: &binding.runtime_id,
                    generation: ctx.runtime_generation,
                    home_identity: &expected.home_identity,
                },
            )
            .await?;
        let adapter = self.dependencies.adapter.as_ref();
        let handle = RuntimeHandle::new(&binding.runtime_id);
        let status = adapter
            .runtime_status(&handle)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        status
            .validate_for(&layer3_adapter::RuntimeStatusRequest {
                sandbox_id: ctx.sandbox_id.to_string(),
                generation: ctx.runtime_generation,
                home_identity: expected.home_identity.clone(),
            })
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if !status.installation_ready
            || status.restore_pending
            || status.boot_id != expected.observed_boot
        {
            return Err(SandboxStoreError::Conflict);
        }
        crate::sandbox::receiver_incarnation::bind_verified_receiver(
            store,
            adapter,
            ctx,
            &reservation,
            &handle,
            &status,
        )
        .await
    }
}
