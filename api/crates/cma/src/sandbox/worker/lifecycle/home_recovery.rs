use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};
use layer3_adapter::{
    AdapterError, RetainedStartupPolicyControl, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeProvisionRequest, RuntimeStatus, RuntimeStatusRequest,
};

use super::super::support::{adapter_failure, WorkerFailure};
use super::super::SandboxWorker;
use super::support::RetainedEffectError;
use super::support::{lifecycle_lease, model_error};
use crate::sandbox::runtime_attachment::retained_runtime_request;

impl SandboxWorker {
    pub(super) fn retained_startup_policy(
        &self,
    ) -> Result<&dyn RetainedStartupPolicyControl, WorkerFailure> {
        self.dependencies
            .adapter
            .retained_startup_policy()
            .ok_or_else(|| {
                WorkerFailure::retryable("retained runtime startup policy is unavailable")
            })
    }

    pub(super) async fn verify_lifecycle_home(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        if sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .is_some_and(|state| state.quiescence.is_none())
        {
            return self.quiesce_unpublished_runtime(sandbox, now).await;
        }
        if let Err(failure) = self.verify_retained_home_and_absence(&sandbox).await {
            return self.handle_lifecycle_failure(sandbox, failure, now).await;
        }
        let source = sandbox.retained_home_recovery().ok_or_else(|| {
            SandboxStoreError::Corrupt("retained home recovery source is absent".into())
        })?;
        let stamp = rfc3339_at(now);
        let lease = lifecycle_lease(&sandbox, &self.config.holder)?;
        let mut next = sandbox.clone();
        next.complete_lifecycle_home_verification(
            source,
            &lease.holder,
            lease.fence,
            stamp.clone(),
        )
        .map_err(model_error)?;
        self.complete_sandbox_only_phase(sandbox, next, stamp).await
    }

    pub(super) async fn verify_retained_home_and_absence(
        &self,
        sandbox: &Sandbox,
    ) -> Result<(), WorkerFailure> {
        sandbox
            .require_unpublished_runtime_quiescence()
            .map_err(|_| {
                WorkerFailure::retryable("original runtime quiescence has not been recorded")
            })?;
        let source = sandbox
            .retained_home_recovery()
            .ok_or_else(missing_source)?;
        source.validate_for(sandbox).map_err(|_| missing_source())?;
        let attachment = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(missing_source)?;
        if attachment.request.policy.is_native_vct()
            && sandbox.lifecycle.suspended_runtime.is_none()
        {
            return Err(WorkerFailure::terminal_security(
                "retained home recovery has no original runtime authority; storage was preserved",
            ));
        }
        let volumes = self
            .dependencies
            .adapter
            .home_volumes()
            .ok_or_else(missing_source)?;
        volumes.verify(&attachment).await.map_err(adapter_failure)?;
        if !self
            .lifecycle_state_matches(sandbox)
            .await
            .map_err(|_| WorkerFailure::retryable("home recovery authority is unavailable"))?
        {
            return Err(WorkerFailure::retryable(
                "home recovery authority was superseded",
            ));
        }
        let old = |observation: &layer3_adapter::RuntimeObservation| {
            observation.sandbox_id == sandbox.id.as_str()
                && observation.generation <= source.source_generation
                && sandbox
                    .lifecycle
                    .suspended_runtime
                    .as_ref()
                    .is_none_or(|binding| binding.runtime_id != observation.handle.0)
        };
        let retained = sandbox.admitted_retained_runtime_transition();
        for observation in self
            .dependencies
            .adapter
            .runtime_inventory()
            .await
            .map_err(adapter_failure)?
            .iter()
            .filter(|observation| old(observation))
        {
            if retained.is_some() {
                return Err(WorkerFailure::retryable(
                    "another runtime exists for the admitted retained home",
                ));
            }
            // Older recovery records can lack a retained binding. Their original
            // storage-owning object must never become process cleanup.
            if observation.handle.as_str().starts_with("agent-sandbox:") {
                return Err(WorkerFailure::terminal_security(
                    "retained runtime authority is unavailable; storage was preserved",
                ));
            }
            self.dependencies
                .adapter
                .reclaim_runtime(observation)
                .await
                .map_err(adapter_failure)?;
        }
        if self
            .dependencies
            .adapter
            .runtime_inventory()
            .await
            .map_err(adapter_failure)?
            .iter()
            .any(old)
        {
            return Err(WorkerFailure::retryable(
                "previous runtime removal is still in progress",
            ));
        }
        if sandbox.lifecycle.runtime_provision.is_none() {
            if let Some(binding) = sandbox.lifecycle.suspended_runtime.as_deref() {
                let request = crate::sandbox::runtime_attachment::recovery_runtime_request(
                    sandbox,
                    binding,
                    &self.config.deployment_id,
                )
                .map_err(adapter_failure)?;
                if let Some(transition) = retained {
                    // The grant already required a stopped predecessor. A new
                    // suspension could change provider state after that proof expired.
                    let predecessor = self
                        .retained_startup_policy()?
                        .inspect_retained_startup_policy(&request)
                        .await
                        .map_err(|_| {
                            WorkerFailure::retryable(
                                "the admitted stopped predecessor could not be verified",
                            )
                        })?;
                    if predecessor != transition.request.predecessor {
                        return Err(WorkerFailure::retryable(
                            "the admitted stopped predecessor has changed",
                        ));
                    }
                    return volumes.verify(&attachment).await.map_err(adapter_failure);
                }
                if sandbox
                    .lifecycle
                    .unpublished_recovery
                    .as_ref()
                    .is_some_and(|state| state.proof.boot_id.is_none())
                {
                    // A completed suspension can lose its reply. Its exact
                    // retained provider graph proves replay without a vanished Pod.
                    if self
                        .dependencies
                        .adapter
                        .verify_suspended_runtime(&request)
                        .await
                        .is_ok()
                    {
                        return volumes.verify(&attachment).await.map_err(adapter_failure);
                    }
                    // Read the full Agent set and current authority, then re-read
                    // the exact stopped container immediately before suspension.
                    let source =
                        self.nonexecuting_recovery_request(sandbox)
                            .await
                            .map_err(|_| {
                                WorkerFailure::retryable(
                                    "original nonexecuting runtime evidence changed; home retained",
                                )
                            })?;
                    self.dependencies
                        .adapter
                        .runtime_recovery()
                        .ok_or_else(missing_source)?
                        .suspend_nonexecuting_recovery(&source)
                        .await
                        .map_err(|_| {
                            WorkerFailure::retryable(
                                "original nonexecuting runtime is not yet verified; home retained",
                            )
                        })?;
                    return volumes.verify(&attachment).await.map_err(adapter_failure);
                }
                self.dependencies
                    .adapter
                    // A lost process does not imply a suspended provider object.
                    // Repeating suspension is safe after a lost acknowledgement.
                    .suspend_runtime(&request)
                    .await
                    .map_err(adapter_failure)?;
            }
        }
        volumes.verify(&attachment).await.map_err(adapter_failure)
    }

    pub(super) async fn verify_native_runtime(
        &self,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        generation: u64,
        credentialed: bool,
    ) -> Result<RuntimeStatus, WorkerFailure> {
        let source = sandbox
            .retained_home_recovery()
            .ok_or_else(missing_source)?;
        source.validate_for(sandbox).map_err(|_| missing_source())?;
        if generation <= source.source_generation {
            return Err(WorkerFailure::terminal_security(
                "replacement runtime generation did not advance",
            ));
        }
        let status = self
            .dependencies
            .adapter
            .runtime_status(runtime)
            .await
            .map_err(adapter_failure)?;
        status
            .validate_for(&RuntimeStatusRequest {
                sandbox_id: sandbox.id.to_string(),
                generation,
                home_identity: source.home_identity.clone(),
            })
            .map_err(adapter_failure)?;
        if !status.installation_ready
            || status.restore_pending
            || status.credential_ready != credentialed
            || status.agent_processes != 0
        {
            return Err(WorkerFailure::terminal_security(
                "retained runtime does not prove completed home recovery",
            ));
        }
        Ok(status)
    }

    pub(super) async fn verify_retained_policy_readback(
        &self,
        handle: &RuntimeHandle,
        transition: &layer2_core::sandbox::RetainedRuntimeTransition,
        boot_id: &str,
    ) -> Result<layer3_adapter::RuntimeStartupPolicyObservation, WorkerFailure> {
        let runtime = RuntimeStatusRequest {
            sandbox_id: transition.request.sandbox_id.to_string(),
            generation: transition.successor_generation,
            home_identity: transition.request.predecessor.home_identity.clone(),
        };
        self.retained_startup_policy()?
            .verify_retained_startup_policy(
                handle,
                &layer3_adapter::RetainedStartupPolicyReadback {
                    runtime: &runtime,
                    boot_id,
                    image: &transition.request.target_image,
                    config_digest: &transition.request.target_config_digest,
                    expectation:
                        layer3_adapter::RetainedStartupPolicyExpectation::HistoricalJournal {
                            enabled: transition.request.journal_recovery,
                        },
                },
            )
            .await
            .map_err(|_| {
                WorkerFailure::retryable(
                    "retained runtime startup policy could not be confirmed on the admitted boot",
                )
            })
    }

    pub(super) async fn accept_lifecycle_home(
        &self,
        sandbox: Sandbox,
        runtime: &RuntimeHandle,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let generation = sandbox
            .runtime
            .as_ref()
            .and_then(|binding| binding.provision_generation)
            .ok_or_else(|| {
                SandboxStoreError::Corrupt("native runtime generation is absent".into())
            })?;
        if let Err(failure) = self
            .verify_native_runtime(&sandbox, runtime, generation, true)
            .await
        {
            return self.handle_lifecycle_failure(sandbox, failure, now).await;
        }
        let stamp = rfc3339_at(now);
        let lease = lifecycle_lease(&sandbox, &self.config.holder)?;
        let mut next = sandbox.clone();
        next.complete_lifecycle_home_restore(&lease.holder, lease.fence, stamp.clone())
            .map_err(model_error)?;
        self.complete_sandbox_only_phase(sandbox, next, stamp).await
    }
}

fn missing_source() -> WorkerFailure {
    WorkerFailure::terminal_security("the exact retained home recovery source is unavailable")
}

impl SandboxWorker {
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
        home.validate_for(sandbox)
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
