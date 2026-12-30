use cma_operation_runner::fenced_timeout::{
    revive::{resume_retained, RetainedRevivePort},
    revive_rules::{revive_boot_allowed, revive_inspection_matches, ReviveBoot, ReviveInspection},
};
use cma_sandbox_ops::worker::lifecycle::reopen_rules::reopen_handle_matches;
pub(super) use cma_sandbox_ops::worker::lifecycle::revive::retained_revive_successor;
use cma_sandbox_ops::worker::lifecycle::revive::{
    admits_successor, revive_authority_matches, select_recorded_image, stopped_predecessor_matches,
    RetainedSource, StoppedPredecessor,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{AdapterError, RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus};

use super::super::fenced_timeout::{OperationContext, PhaseBError};
use super::super::SandboxWorker;
use super::support::RetainedEffectError;
use crate::sandbox::runtime_attachment::retained_runtime_request;

struct ReviveEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a crate::store::MongoSandboxStore,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
    binding: &'a layer2_core::sandbox::RuntimeBinding,
    previous: layer3_adapter::RuntimeAdoptionRequest,
    home_identity: &'a str,
    generation: u64,
    funded_until: Option<u64>,
}

impl RetainedRevivePort for ReviveEffects<'_> {
    type Target = layer3_adapter::RuntimeAdoptionRequest;
    type Dispatch = (String, String);
    type Launch = RuntimeProvisionRequest;
    type Permit = layer3_adapter::RuntimeTransitionPermit;
    type Receipt = (RuntimeHandle, RuntimeStatus);
    type Error = RetainedEffectError;

    fn has_resume_permit(&self) -> Result<bool, Self::Error> {
        crate::sandbox::worker::revive_resume_replay_permit(self.ctx)
            .map(|permit| permit.is_some())
            .map_err(super::support::retained_scope_error)
    }

    fn has_stopped_predecessor(&self) -> Result<bool, Self::Error> {
        crate::sandbox::worker::stopped_sandbox_provider(self.ctx)
            .map(|stopped| stopped.is_some())
            .map_err(super::support::retained_scope_error)
    }

    async fn dispatch(&self) -> Result<Option<Self::Dispatch>, Self::Error> {
        self.store
            .read_revive_receiver_dispatch(self.ctx)
            .await
            .map(|dispatch| dispatch.map(|dispatch| (dispatch.runtime_id, dispatch.boot_id)))
            .map_err(super::support::retained_store_error)
    }

    async fn inspect_dispatched(
        &self,
        successor: &Self::Target,
        (runtime_id, _): &Self::Dispatch,
    ) -> Result<Self::Receipt, Self::Error> {
        // A replay may land on a worker still caching the suspended generation
        // under this same handle. Prove the successor before reading status.
        let adapter = &self.worker.dependencies.adapter;
        let Some(inspected) = adapter.inspect_runtime(successor).await? else {
            return Err(AdapterError::Unavailable("retained runtime not observed".into()).into());
        };
        let observed = inspected.observation;
        if !revive_inspection_matches(
            self.previous.handle.as_str(),
            runtime_id,
            self.sandbox.id.as_str(),
            self.generation,
            ReviveInspection {
                handle: observed.handle.as_str(),
                sandbox: &observed.sandbox_id,
                generation: observed.generation,
                running: observed.lifecycle.is_running(),
            },
        ) {
            return Err(AdapterError::Rejected("retained runtime identity changed".into()).into());
        }
        let handle = observed.handle;
        let status = match inspected.status {
            Some(status) => status,
            None => adapter.runtime_status(&handle).await?,
        };
        Ok((handle, status))
    }

    fn prepare_resume(&self, request: Self::Target) -> Self::Launch {
        let mut successor = RuntimeProvisionRequest::new(self.generation, request.spec);
        successor.funded_until = self.funded_until;
        successor
    }

    async fn reserve_resume(&self) -> Result<Self::Permit, Self::Error> {
        self.worker
            .retained_transition_permit(
                self.store,
                self.ctx,
                self.sandbox,
                &self.previous,
                layer3_adapter::RuntimeTransitionAction::Resume,
                "revive.resume",
            )
            .await
    }

    fn check_placement(&self) -> Result<(), Self::Error> {
        require_provider_placement(self.ctx)
    }

    async fn resume(
        &self,
        successor: Self::Launch,
        permit: Self::Permit,
    ) -> Result<Self::Receipt, Self::Error> {
        let adapter = &self.worker.dependencies.adapter;
        let handle = adapter
            .resume_runtime_with_permit(&self.previous, &successor, &permit)
            .await?;
        if !reopen_handle_matches(self.previous.handle.as_str(), handle.as_str()) {
            return Err(
                AdapterError::Rejected("Op 7 changed the retained runtime handle".into()).into(),
            );
        }
        let status = adapter.runtime_status(&handle).await?;
        Ok((handle, status))
    }

    fn verify_successor(
        &self,
        dispatch: Option<&Self::Dispatch>,
        (handle, status): Self::Receipt,
    ) -> Result<Self::Receipt, Self::Error> {
        status
            .validate_for(&layer3_adapter::RuntimeStatusRequest {
                sandbox_id: self.sandbox.id.to_string(),
                generation: self.generation,
                home_identity: self.home_identity.to_owned(),
            })
            .map_err(AdapterError::from)?;
        if !revive_boot_allowed(
            self.binding.boot_id.as_deref(),
            dispatch.map(|(_, boot)| boot.as_str()),
            ReviveBoot {
                id: &status.boot_id,
                installation_ready: status.installation_ready,
                restore_pending: status.restore_pending,
            },
        ) {
            return Err(AdapterError::Rejected(
                "Op 7 successor boot did not confirm the retained home".into(),
            )
            .into());
        }
        Ok((handle, status))
    }
}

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
    use cma_sandbox_ops::worker::authority_rules::{receiver_matches, ReceiverCoordinates};
    let recorded = batch
        .request()
        .provenance
        .as_ref()
        .map(|provenance| ReceiverCoordinates {
            sandbox: &provenance.runtime.sandbox_id,
            generation: provenance.runtime.generation,
            home: &provenance.runtime.home_identity,
            boot: &provenance.runtime.boot_id,
        });
    if !receiver_matches(
        recorded,
        ReceiverCoordinates {
            sandbox: &identity.sandbox_id,
            generation: identity.generation,
            home: &identity.home_identity,
            boot: &identity.boot_id,
        },
    ) {
        return Err(AdapterError::Rejected(
            "Revive payload receiver differs from verified boot".into(),
        )
        .into());
    }
    Ok(identity)
}

#[path = "revive_predecessor.rs"]
mod predecessor;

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
        if !revive_authority_matches(
            sandbox.status == SandboxStatus::Reviving,
            ctx.sandbox_id.as_str(),
            sandbox.id.as_str(),
            ctx.runtime_generation,
            generation,
            sandbox.lifecycle.runtime_generation_high_water,
            sandbox.runtime.is_some(),
        ) {
            return Err(RetainedEffectError::CustodyLost);
        }
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .filter(|binding| {
                select_recorded_image(Some(binding.runtime_version.as_str()), admitted_image)
                    .is_some()
            })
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
        if !admits_successor(admitted_image, home.source_generation, generation) {
            return Err(AdapterError::Rejected("Op 7 admission changed".into()).into());
        }

        let previous = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let successor = retained_revive_successor(sandbox, &previous, generation);
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(binding.runtime_version.as_str()),
            "Op 7 must launch the recorded image",
        );
        let (handle, status) = resume_retained(
            &ReviveEffects {
                worker: self,
                store,
                ctx,
                sandbox,
                binding,
                previous,
                home_identity: &home.home_identity,
                generation,
                funded_until,
            },
            successor,
        )
        .await?;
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
        let sandbox = store
            .get_sandbox(&ctx.sandbox_id)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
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
