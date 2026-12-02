use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{
    AdapterError, RetainedStartupPolicyControl, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeProvisionRequest, RuntimeStatus, RuntimeStatusRequest, RuntimeTransitionPermit,
};

use super::super::support::WorkerFailure;
use super::super::SandboxWorker;
use super::support::RetainedEffectError;
use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

#[async_trait::async_trait]
pub(super) trait RetainedTransitionPermitStore: Sync {
    async fn read_or_reserve(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError>;
}

#[async_trait::async_trait]
impl RetainedTransitionPermitStore for MongoSandboxStore {
    async fn read_or_reserve(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_transition_permit(ctx, expected, proposed)
            .await
    }
}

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
        self.resume_retained_sandbox_with(
            store,
            ctx,
            sandbox,
            admitted_image,
            generation,
            funded_until,
        )
        .await
    }

    pub(super) async fn resume_retained_sandbox_with(
        &self,
        store: &impl RetainedTransitionPermitStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        admitted_image: &str,
        generation: u64,
        funded_until: Option<u64>,
    ) -> Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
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
        store: &impl RetainedTransitionPermitStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        adoption: &layer3_adapter::RuntimeAdoptionRequest,
        action: layer3_adapter::RuntimeTransitionAction,
        effect: &str,
    ) -> std::result::Result<layer3_adapter::RuntimeTransitionPermit, RetainedEffectError> {
        let unavailable = |error: layer2_core::sandbox::store::SandboxStoreError| {
            AdapterError::Unavailable(error.to_string())
        };
        match store
            .read_or_reserve(ctx, sandbox, None)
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
            .read_or_reserve(ctx, sandbox, Some(&proposed))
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
