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
        batch.require_dispatch(runtime, dispatch)?;
        let adapter = self.dependencies.adapter.as_ref();
        let prepared = adapter
            .prepare_revive_receiver(runtime, receiver)
            .await
            .map_err(|error| match error {
                AdapterError::AccessRevoked | AdapterError::Rejected(_) => {
                    RetainedEffectError::CustodyLost
                }
                AdapterError::RuntimeCapacity(_) => {
                    AdapterError::Unavailable(error.to_string()).into()
                }
                other => other.into(),
            })?;
        let send = crate::sandbox::worker::with_confirmed_sandbox_receiver(
            ctx,
            runtime,
            receiver,
            layer3_adapter::hosted::PreparedReviveReceiver::send(
                batch.send(adapter, runtime, dispatch),
            ),
        );
        match prepared {
            Some(receiver) => {
                let mut result = None;
                receiver
                    .run(std::pin::pin!(async {
                        result = Some(send.await);
                    }))
                    .await;
                result.ok_or(RetainedEffectError::CustodyLost)?
            }
            None => send.await,
        }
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
        let successor = retained_revive_successor(sandbox, &previous, generation);
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(binding.runtime_version.as_str()),
            "Op 7 must launch the recorded image",
        );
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
        let (handle, status) = if let Some(dispatch) = &dispatched {
            // A replay may land on a worker still caching the suspended generation
            // under this same handle. Prove the successor before reading status.
            let Some(inspected) = adapter.inspect_runtime(&successor).await? else {
                return Err(
                    AdapterError::Unavailable("retained runtime not observed".into()).into(),
                );
            };
            let handle = inspected.observation.handle;
            if handle != previous.handle
                || handle.0 != dispatch.runtime_id
                || inspected.observation.generation != generation
                || inspected.observation.sandbox_id != sandbox.id.as_str()
                || !inspected.observation.lifecycle.is_running()
            {
                return Err(
                    AdapterError::Rejected("retained runtime identity changed".into()).into(),
                );
            }
            let status = match inspected.status {
                Some(status) => status,
                None => adapter.runtime_status(&handle).await?,
            };
            (handle, status)
        } else {
            let mut successor = RuntimeProvisionRequest::new(generation, successor.spec);
            successor.funded_until = funded_until;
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
            let handle = adapter
                .resume_runtime_with_permit(&previous, &successor, &permit)
                .await?;
            if handle != previous.handle {
                return Err(AdapterError::Rejected(
                    "Op 7 changed the retained runtime handle".into(),
                )
                .into());
            }
            let status = adapter.runtime_status(&handle).await?;
            (handle, status)
        };
        status
            .validate_for(&layer3_adapter::RuntimeStatusRequest {
                sandbox_id: sandbox.id.to_string(),
                generation,
                home_identity: home.home_identity.clone(),
            })
            .map_err(AdapterError::from)?;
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

    // formal: blocked — Match the suspended provider version and store the complete evidence when available before the Resume permit. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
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
        use cma_operation_runner::workspace::displacement::{
            workspace_transition_path, WorkspaceTransitionPath,
        };
        use layer3_adapter::RuntimeTransitionAction;

        require_provider_placement(ctx)?;
        let scoped_replay = match action {
            RuntimeTransitionAction::Resume => revive_resume_replay_permit(ctx),
            RuntimeTransitionAction::Suspend => pause_suspend_replay_permit(ctx),
        }
        .map_err(super::support::retained_scope_error)?;
        let resume = action == RuntimeTransitionAction::Resume;
        let runtime_loss = sandbox.is_runtime_loss_revive(&ctx.lease);
        let initial = workspace_transition_path(
            scoped_replay.is_some(), resume, None, None, runtime_loss, None,
        );
        let stopped = match initial {
            WorkspaceTransitionPath::Replay => {
                let expected = scoped_replay.as_ref().ok_or(RetainedEffectError::CustodyLost)?;
                return match store
                    .retained_transition_permit(ctx, sandbox, None)
                    .await
                    .map_err(super::support::retained_store_error)?
                {
                    Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit))
                        if permit == *expected =>
                    {
                        Ok(permit)
                    }
                    _ => Err(RetainedEffectError::CustodyLost),
                };
            }
            WorkspaceTransitionPath::ReadStopped => Some(
                stopped_sandbox_provider(ctx)
                    .map_err(super::support::retained_scope_error)?
                    .ok_or(RetainedEffectError::CustodyLost)?,
            ),
            WorkspaceTransitionPath::Prepare => None,
            _ => return Err(RetainedEffectError::CustodyLost),
        };

        // Fresh attempts already proved no prior transition permit in Mongo;
        // the fenced reservation below rejects any unexpected pre-existing permit.
        let key = ctx.keys().supervisor_operation_key(effect);
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(adoption, key.as_str(), action)
            .await?;
        let stopped_identity = stopped
            .as_ref()
            .map(|value| (value.uid.as_str(), value.resource_version.as_str()));
        let proposed_identity = Some((proposed.controller_uid.as_str(), proposed.resource_version.as_str()));
        let decision = workspace_transition_path(
            false, resume, stopped_identity, proposed_identity, runtime_loss, None,
        );
        if decision == WorkspaceTransitionPath::Refuse {
            return Err(AdapterError::Rejected(
                "Op 7 retained provider revision changed before Resume admission".into(),
            )
            .into());
        }
        require_provider_placement(ctx)?;
        let qualified_stopped = if decision == WorkspaceTransitionPath::ObserveStop {
            let stopped = stopped.as_ref().ok_or(RetainedEffectError::CustodyLost)?;
            let captured = store
                .observe_workspace_predecessor_pod(sandbox)
                .await
                .map_err(super::support::retained_store_error)?;
            if let (Some(policy), Some(captured)) = (
                self.dependencies.adapter.retained_startup_policy(),
                captured,
            ) {
                match policy
                    .verify_retained_predecessor_absent(adoption, stopped, &captured)
                    .await
                {
                    Ok(()) => Some((stopped, captured)),
                    Err(error) => {
                        tracing::debug!(sandbox_id = %sandbox.id, %error, "Complete predecessor observation unavailable");
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };
        require_provider_placement(ctx)?;
        let final_path = workspace_transition_path(
            false, resume, stopped_identity, proposed_identity, runtime_loss,
            Some(qualified_stopped.is_some()),
        );
        let reserved = match (final_path, qualified_stopped) {
            (WorkspaceTransitionPath::ReserveWithStop, Some((stopped, captured))) => {
                store
                    .retained_runtime_loss_resume_permit(
                        ctx, sandbox, &proposed, stopped, &captured,
                    )
                    .await
            }
            (WorkspaceTransitionPath::Reserve, _) => {
                store
                    .retained_transition_permit(ctx, sandbox, Some(&proposed))
                    .await
            }
            _ => return Err(RetainedEffectError::CustodyLost),
        };
        match reserved.map_err(super::support::retained_store_error)? {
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
