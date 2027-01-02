use cma_core_store::retained_provider_readback::ReviveBatchDispatch;
use cma_operation_runner::fenced_timeout::{
    revive::{resume_retained, RetainedRevivePort},
    revive_rules::{
        qualify_revive_successor, resume_needs_stopped_predecessor,
        retained_home_resume_permit_matches, revive_inspection_route,
        revive_payload_receiver_matches, ReviveBoot, ReviveInspection, ReviveInspectionRoute,
        ReviveReceiverIdentity, ReviveSuccessorRefusal,
    },
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};

use super::super::fenced_timeout::{OperationContext, PhaseBError};
use super::super::SandboxWorker;
use super::support::RetainedEffectError;
use crate::sandbox::runtime_attachment::retained_runtime_request;

/// The durable dispatch and the outbound payload must name the same receiver.
// formal: blocked — Bind the Wire observation to the requested receiver before dispatch. | Runtime Status and Wire batch representations | cma_operation_runner::fenced_timeout::revive_rules::revive_payload_receiver_matches decides the exact provenance comparison. | sandbox::worker::lifecycle::reopen_owned::tests::revive_rejects_a_changed_payload_receiver_before_dispatch
pub(super) fn revive_receiver_identity(
    batch: &super::reopen_owned::RetainedReopenBatch,
    observed: &RuntimeStatus,
) -> Result<layer3_adapter::wire::v4::RuntimeIdentity, RetainedEffectError> {
    let planned = batch
        .request()
        .provenance
        .as_ref()
        .map(|provenance| ReviveReceiverIdentity {
            sandbox: &provenance.runtime.sandbox_id,
            generation: provenance.runtime.generation,
            home: &provenance.runtime.home_identity,
            boot: &provenance.runtime.boot_id,
        });
    let observed = ReviveReceiverIdentity {
        sandbox: &observed.sandbox_id,
        generation: observed.generation,
        home: &observed.home_identity,
        boot: &observed.boot_id,
    };
    if !revive_payload_receiver_matches(observed, planned) {
        return Err(AdapterError::Rejected(
            "Revive payload receiver differs from verified boot".into(),
        )
        .into());
    }
    Ok(layer3_adapter::wire::v4::RuntimeIdentity {
        sandbox_id: observed.sandbox.to_owned(),
        generation: observed.generation,
        home_identity: observed.home.to_owned(),
        boot_id: observed.boot.to_owned(),
    })
}

struct RetainedReviveEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a crate::store::MongoSandboxStore,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
    previous: &'a RuntimeAdoptionRequest,
    previous_boot: Option<&'a str>,
    home_identity: &'a str,
    funded_until: Option<u64>,
}

impl RetainedRevivePort for RetainedReviveEffects<'_> {
    type Target = RuntimeAdoptionRequest;
    type Dispatch = ReviveBatchDispatch;
    type Launch = RuntimeProvisionRequest;
    type Permit = RuntimeTransitionPermit;
    type Receipt = (RuntimeHandle, RuntimeStatus);
    type Error = RetainedEffectError;

    // formal: no decision — Project scoped Resume permit presence.
    fn has_resume_permit(&self) -> Result<bool, Self::Error> {
        crate::sandbox::worker::revive_resume_replay_permit(self.ctx)
            .map(|permit| permit.is_some())
            .map_err(super::support::retained_scope_error)
    }

    // formal: no decision — Project the authoritative stopped predecessor observation.
    fn has_stopped_predecessor(&self) -> Result<bool, Self::Error> {
        crate::sandbox::worker::stopped_sandbox_provider(self.ctx)
            .map(|stopped| stopped.is_some())
            .map_err(super::support::retained_scope_error)
    }

    // formal: core — Supply the original retained dispatch including its exact runtime and boot. | MongoSandboxStore::read_revive_receiver_dispatch
    async fn dispatch(&self) -> Result<Option<Self::Dispatch>, Self::Error> {
        self.store
            .read_revive_receiver_dispatch(self.ctx)
            .await
            .map_err(super::support::retained_store_error)
    }

    // formal: blocked — Inspect once and read status only when the exact observed runtime has none. | Provider awaits | fenced_timeout::revive_rules::revive_inspection_route selects absence, rejection, embedded status or a read of the observed handle. | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::provider_replay_tests::registered_revive_refuses_contradictory_inspection_before_status_read
    async fn inspect_dispatched(
        &self,
        target: &Self::Target,
        dispatch: &Self::Dispatch,
    ) -> Result<Self::Receipt, Self::Error> {
        let adapter = &self.worker.dependencies.adapter;
        let (observed, embedded_status) = adapter
            .inspect_runtime(target)
            .await?
            .map_or((None, None), |inspected| (Some(inspected.observation), inspected.status));
        let route = revive_inspection_route(
            self.previous.handle.as_str(),
            &dispatch.runtime_id,
            self.sandbox.id.as_str(),
            self.ctx.runtime_generation,
            observed.as_ref().map(|observed| {
                (
                    ReviveInspection {
                        handle: observed.handle.as_str(),
                        sandbox: &observed.sandbox_id,
                        generation: observed.generation,
                        running: observed.lifecycle.is_running(),
                    },
                    embedded_status,
                )
            }),
        );
        match route {
            ReviveInspectionRoute::Unobserved => {
                Err(AdapterError::Unavailable("retained runtime not observed".into()).into())
            }
            ReviveInspectionRoute::Refuse => {
                Err(AdapterError::Rejected("retained runtime identity changed".into()).into())
            }
            ReviveInspectionRoute::UseObserved(handle, status) => {
                Ok((RuntimeHandle(handle.to_owned()), status))
            }
            ReviveInspectionRoute::ReadStatus(handle) => {
                let handle = RuntimeHandle(handle.to_owned());
                let status = adapter.runtime_status(&handle).await?;
                Ok((handle, status))
            }
        }
    }

    // formal: no decision — Preserve the admitted spec, runtime generation and funding.
    fn prepare_resume(&self, target: Self::Target) -> Self::Launch {
        let mut request = RuntimeProvisionRequest::new(self.ctx.runtime_generation, target.spec);
        request.funded_until = self.funded_until;
        request
    }

    // formal: core — Reserve or read the original exact Resume permit. | SandboxWorker::retained_transition_permit
    async fn reserve_resume(&self) -> Result<Self::Permit, Self::Error> {
        self.worker
            .retained_transition_permit(
                self.store,
                self.ctx,
                self.sandbox,
                self.previous,
                RuntimeTransitionAction::Resume,
                "revive.resume",
            )
            .await
    }

    // formal: core — Check the current payer against the stored Resume permit. | MongoSandboxStore::check_retained_revive_start
    async fn check_start(&self, permit: &Self::Permit) -> Result<(), Self::Error> {
        self.store
            .check_retained_revive_start(self.ctx, self.sandbox, permit)
            .await
            .map_err(super::support::retained_store_error)
    }

    // formal: core — Check the same operation's current local placement. | require_provider_placement
    fn check_placement(&self) -> Result<(), Self::Error> {
        require_provider_placement(self.ctx)
    }

    // formal: core — Read status only for the exact resumed handle. | cma_core_store::rules::retained_text
    async fn resume(
        &self,
        launch: Self::Launch,
        permit: Self::Permit,
    ) -> Result<Self::Receipt, Self::Error> {
        let adapter = &self.worker.dependencies.adapter;
        let handle = adapter
            .resume_runtime_with_permit(self.previous, &launch, &permit)
            .await?;
        if cma_core_store::rules::retained_text(
            Some(handle.as_str()),
            self.previous.handle.as_str(),
        )
        .is_err()
        {
            return Err(
                AdapterError::Rejected("Op 7 changed the retained runtime handle".into()).into()
            );
        }
        let status = adapter.runtime_status(&handle).await?;
        Ok((handle, status))
    }

    // formal: blocked — Validate and return the exact successor status. | Runtime Status and Wire error representations | cma_operation_runner::fenced_timeout::revive_rules::qualify_revive_successor preserves the status refusal before the boot decision. | sandbox::worker::lifecycle::home_recovery::tests::revive_successor_checks_the_actual_status_and_boot
    fn verify_successor(
        &self,
        dispatch: Option<&Self::Dispatch>,
        (handle, status): Self::Receipt,
    ) -> Result<Self::Receipt, Self::Error> {
        let request = layer3_adapter::RuntimeStatusRequest {
            sandbox_id: self.sandbox.id.to_string(),
            generation: self.ctx.runtime_generation,
            home_identity: self.home_identity.to_owned(),
        };
        validate_revive_successor(
            &request,
            self.previous_boot,
            dispatch.map(|record| record.boot_id.as_str()),
            &status,
        )?;
        Ok((handle, status))
    }
}

// formal: blocked — Qualify the actual Wire observation with its original request. | Runtime Status and Wire error representations | qualify_revive_successor combines the actual Wire validation and the boot in the same status, selecting the original refusal. | sandbox::worker::lifecycle::home_recovery::tests::revive_successor_checks_the_actual_status_and_boot
fn validate_revive_successor(
    request: &layer3_adapter::RuntimeStatusRequest,
    predecessor: Option<&str>,
    dispatched: Option<&str>,
    status: &RuntimeStatus,
) -> Result<(), RetainedEffectError> {
    qualify_revive_successor(
        status.validate_for(request),
        predecessor,
        dispatched,
        ReviveBoot {
            id: &status.boot_id,
            installation_ready: status.installation_ready,
            restore_pending: status.restore_pending,
        },
    )
    .map_err(|refusal| {
        match refusal {
            ReviveSuccessorRefusal::Status(error) => AdapterError::from(error),
            ReviveSuccessorRefusal::Boot => {
                AdapterError::Rejected("Op 7 successor boot did not confirm the retained home".into())
            }
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revive_successor_checks_the_actual_status_and_boot() {
        let mut status: RuntimeStatus = serde_json::from_value(serde_json::json!({
            "sandbox_id": "sandbox",
            "generation": 8,
            "home_identity": "a".repeat(43),
            "boot_id": "b".repeat(32),
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap();
        let request = layer3_adapter::RuntimeStatusRequest {
            sandbox_id: status.sandbox_id.clone(),
            generation: status.generation,
            home_identity: status.home_identity.clone(),
        };
        assert!(validate_revive_successor(&request, None, Some(&status.boot_id), &status).is_ok());
        assert!(matches!(
            validate_revive_successor(&request, Some(&status.boot_id), None, &status),
            Err(RetainedEffectError::Adapter(AdapterError::Rejected(message)))
                if message == "Op 7 successor boot did not confirm the retained home"
        ));
        status.generation += 1;
        assert!(matches!(
            validate_revive_successor(&request, Some(&status.boot_id), None, &status),
            Err(RetainedEffectError::Adapter(AdapterError::Rejected(message)))
                if message == "runtime status does not prove the requested identity"
        ));
    }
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
    // formal: open — Source and inspection rules cover the recorded input; complete Home model and successor request qualification are still due.
    pub(crate) async fn resume_retained_sandbox(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        admitted_image: &str,
        generation: u64,
        funded_until: Option<u64>,
    ) -> std::result::Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
        use cma_operation_runner::fenced_timeout::revive_rules::{
            qualify_revive_start_admission, revive_start_source, ReviveStartAdmissionError,
            ReviveStartRefusal,
        };

        let (binding, home, lease) = revive_start_source(
            sandbox.status,
            (ctx.sandbox_id.as_str(), sandbox.id.as_str()),
            (generation, ctx.runtime_generation, sandbox.lifecycle.runtime_generation_high_water),
            sandbox.runtime.is_some(),
            admitted_image,
            sandbox.lifecycle.suspended_runtime.as_deref().map(|binding| {
                (binding.runtime_version.as_str(), binding)
            }),
            sandbox.retained_home_recovery(),
            sandbox.operation_lease().map(|lease| (lease.op_kind, lease)),
        )
        .map_err(|refusal| match refusal {
            ReviveStartRefusal::CustodyLost => RetainedEffectError::CustodyLost,
            ReviveStartRefusal::ChangedImage => {
                AdapterError::Rejected("Op 7 retained image changed".into()).into()
            }
            ReviveStartRefusal::MissingHome => {
                AdapterError::Rejected("Op 7 retained home is absent".into()).into()
            }
        })?;
        qualify_revive_start_admission(
            sandbox.verify_revive_home(home, lease),
            admitted_image,
            generation,
            home.source_generation,
        )
        .map_err(|refusal| match refusal {
            ReviveStartAdmissionError::Home(error) => AdapterError::Rejected(error.to_string()),
            ReviveStartAdmissionError::ChangedAdmission => {
                AdapterError::Rejected("Op 7 admission changed".into())
            }
        })?;

        let previous = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let successor = retained_revive_successor(sandbox, &previous, generation);
        assert_eq!(
            successor.spec.runtime_image.as_deref(),
            Some(binding.runtime_version.as_str()),
            "Op 7 must launch the recorded image",
        );
        let effects = RetainedReviveEffects {
            worker: self,
            store,
            ctx,
            sandbox,
            previous: &previous,
            previous_boot: binding.boot_id.as_deref(),
            home_identity: &home.home_identity,
            funded_until,
        };
        let (handle, status) = resume_retained(&effects, successor).await?;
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

    // formal: blocked — Read the stopped predecessor only for a fresh Resume and verify its exact provider version before reserving. | Provider effects and MongoDB session | resume_needs_stopped_predecessor and retained_home_resume_permit_matches guard the observation and permit. | sandbox::worker_tests::lifecycle_queue_tests::provider_replay_tests::fresh_resume_requires_stopped_provider_before_reserving_a_permit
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
        require_provider_placement(ctx)?;
        let scoped_replay = match action {
            RuntimeTransitionAction::Resume => revive_resume_replay_permit(ctx),
            RuntimeTransitionAction::Suspend => pause_suspend_replay_permit(ctx),
        }
        .map_err(super::support::retained_scope_error)?;
        let stopped = if resume_needs_stopped_predecessor(action, scoped_replay.as_ref()) {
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
            if !retained_home_resume_permit_matches(
                (&stopped.uid, &stopped.resource_version),
                (&proposed.controller_uid, &proposed.resource_version),
            ) {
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
