//! Fenced Pause on the original retained home.

use cma_operation_runner::fenced_timeout::{
    pause::{confirm_retained_cancellation, suspend_retained, PauseObservation, RetainedPausePort},
    pause_effect_receipts::{pause_settle_funding, pause_verify_suspended, PauseVerificationError},
    pause_rules::{
        pause_cancellation_after_fence, pause_cancellation_snapshot_matches,
        pause_publication_receipt, pause_snapshot_read, pause_suspend_eligibility,
        pause_suspend_source, PauseCancellationInspection, PauseCancellationRuntime,
        PauseCancellationSnapshot, PauseSuspendError, PauseSuspendSourceError,
    },
    pause_store_rules::{
        pause_cancel_source, pause_cancel_transition, pause_prepare_plan, pause_serving_status,
        PauseCancellationSource, PausePreparation, PauseServingStatus,
    },
};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{AdapterError, Result};

use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::store::MongoSandboxStore;

use super::{support::RetainedEffectError, SandboxWorker};

pub(in crate::sandbox) struct RetainedPauseReceipt {
    runtime: layer2_core::sandbox::RuntimeBinding,
    home_identity: String,
}

impl RetainedPauseReceipt {
    /// Prepare the paused aggregate from newly checked durable state and the
    /// exact provider suspension receipt. The caller publishes it under Op 6.
    // formal: blocked — Require the exact retained receipt and actual locked lease before the existing Pause transition. | cross-crate call | pause_publication_receipt checks the real receipt and locked lease before complete_lifecycle_runtime_suspension executes pause_suspend_transition and aggregate validation. | sandbox::worker::lifecycle::pause::tests::forward_pause_publication_refuses_a_changed_runtime_binding
    pub(super) fn prepare_publication(
        self,
        current: &Sandbox,
        at: &str,
    ) -> std::result::Result<Sandbox, layer2_core::sandbox::store::SandboxStoreError> {
        use layer2_core::sandbox::store::SandboxStoreError;

        let lease = pause_publication_receipt(
            &self.runtime,
            &self.home_identity,
            current.status,
            current.runtime.as_ref(),
            current
                .retained_home_recovery()
                .map(|home| home.home_identity.as_str()),
            layer2_core::seconds_from_rfc3339(at),
            current.in_flight_operation(),
        )
        .ok_or(SandboxStoreError::Conflict)?;
        let mut next = current.clone();
        next.complete_lifecycle_runtime_suspension(
            &lease.owner_member,
            lease.op_fence,
            at.to_owned(),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(next)
    }
}

struct PauseEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    sandbox: &'a Sandbox,
    ctx: &'a OperationContext,
}

struct PauseInputs<'a> {
    runtime: &'a layer2_core::sandbox::RuntimeBinding,
    home_identity: &'a str,
    adoption: layer3_adapter::RuntimeAdoptionRequest,
    permit: layer3_adapter::RuntimeTransitionPermit,
    agents: Vec<layer2_core::sandbox::Agent>,
}

impl<'a> RetainedPausePort for PauseEffects<'a> {
    type Prepared = PauseInputs<'a>;
    type Finality = RetainedPauseReceipt;
    type Error = PhaseBError;

    fn observations(&self) -> PauseObservation<'_> {
        pause_observation(self.sandbox, self.ctx)
    }

    async fn prepare(&self) -> std::result::Result<Self::Prepared, Self::Error> {
        self.prepare_suspend()
            .await
            .map_err(RetainedEffectError::phase_b)
    }

    fn refused(&self) -> Self::Error {
        PhaseBError::CustodyLost
    }

    fn roster(&self, prepared: &Self::Prepared) -> Vec<layer2_core::sandbox::AgentStatus> {
        prepared.agents.iter().map(|agent| agent.status).collect()
    }

    fn fence_receiver(&self, prepared: &Self::Prepared, index: usize) {
        let agent = &prepared.agents[index];
        self.worker.dependencies.registry.fence(
            &agent.id,
            agent.conversation.runtime_generation,
            agent.work.next_fence,
        );
    }

    fn check_placement(&self, _: &Self::Prepared) -> std::result::Result<(), Self::Error> {
        super::home_recovery::require_provider_placement(self.ctx)
            .map_err(RetainedEffectError::phase_b)
    }

    async fn suspend(&self, prepared: &Self::Prepared) -> std::result::Result<(), Self::Error> {
        self.worker
            .dependencies
            .adapter
            .suspend_runtime_with_permit(&prepared.adoption, &prepared.permit)
            .await
            .map_err(|error| RetainedEffectError::from(error).phase_b())
    }

    // formal: blocked — Await physical absence, then use pause_verify_suspended for the exact receipt or refusal. | async provider effect | The original adoption, runtime and Home feed the check before funding. | sandbox::worker_tests::lifecycle_queue_tests::pause_worker_stack_tests::pause_waits_for_pod_absence_and_keeps_bound_home_on_two_mib_workers
    async fn verify_suspended(
        &self,
        prepared: &Self::Prepared,
    ) -> std::result::Result<Self::Finality, Self::Error> {
        let observed = self
            .worker
            .dependencies
            .adapter
            .verify_suspended_runtime(&prepared.adoption)
            .await
            .map_err(pause_verification_error);
        let (runtime, home_identity) = pause_verify_suspended(
            observed,
            prepared.runtime,
            prepared.home_identity,
            pause_retry_delay(),
        )?;
        tracing::info!(
            sandbox_id = %self.sandbox.id,
            operation_id = %self.ctx.lease.op_id,
            fence = self.ctx.lease.op_fence,
            generation = prepared.adoption.generation,
            home_identity = %home_identity,
            deadline_at_ms = self.ctx.lease.deadline_at_ms,
            "Pause confirmed provider compute absence"
        );
        Ok(RetainedPauseReceipt {
            runtime: runtime.clone(),
            home_identity: home_identity.to_owned(),
        })
    }

    // formal: blocked — Await funding settlement on the same Sandbox after verification. | async funding settlement | pause_settle_funding assigns the existing retry delay to a failed settlement. | sandbox::worker_tests::lifecycle_queue_tests::pause_worker_stack_tests::pause_waits_for_pod_absence_and_keeps_bound_home_on_two_mib_workers
    async fn settle_funding(&self) -> std::result::Result<(), Self::Error> {
        let observed = self
            .worker
            .funding
            .settle(self.sandbox, std::time::SystemTime::now())
            .await;
        pause_settle_funding(observed, pause_retry_delay())
    }
}

// formal: no decision — Project each Layer 3 error tag to the same variant for cma_operation_runner::fenced_timeout::pause_effect_receipts::pause_verify_suspended. The case pause_verification_preserves_the_retained_error_routes checks the original routes.
fn pause_verification_error(error: AdapterError) -> PauseVerificationError {
    match error {
        AdapterError::PromptNotWritten(..) => PauseVerificationError::PromptNotWritten,
        AdapterError::InputAuthorityUnavailable(..) => {
            PauseVerificationError::InputAuthorityUnavailable
        }
        AdapterError::Unavailable(..) => PauseVerificationError::Unavailable,
        AdapterError::DesktopStarting => PauseVerificationError::DesktopStarting,
        AdapterError::DesktopFailed => PauseVerificationError::DesktopFailed,
        AdapterError::NativeClaimNotReady(..) => PauseVerificationError::NativeClaimNotReady,
        AdapterError::Rejected(..) => PauseVerificationError::Rejected,
        AdapterError::InitializeWorkspaceDiscarded(..) => {
            PauseVerificationError::InitializeWorkspaceDiscarded
        }
        AdapterError::AdmittedSandboxSpecDrift => PauseVerificationError::AdmittedSandboxSpecDrift,
        AdapterError::NativePoolConfigurationDrift => {
            PauseVerificationError::NativePoolConfigurationDrift
        }
        AdapterError::NativePoolBindingUidMismatch => {
            PauseVerificationError::NativePoolBindingUidMismatch
        }
        AdapterError::NativePoolTargetWatermarkDrift => {
            PauseVerificationError::NativePoolTargetWatermarkDrift
        }
        AdapterError::NativePoolTargetSuperseded => {
            PauseVerificationError::NativePoolTargetSuperseded
        }
        AdapterError::NativePoolDrainUnrecordedClaim => {
            PauseVerificationError::NativePoolDrainUnrecordedClaim
        }
        AdapterError::NativePoolDrainAttachedMember => {
            PauseVerificationError::NativePoolDrainAttachedMember
        }
        AdapterError::NativePoolDefinitionAbsent { .. } => {
            PauseVerificationError::NativePoolDefinitionAbsent
        }
        AdapterError::AccessRevoked => PauseVerificationError::AccessRevoked,
        AdapterError::StaleFence { .. } => PauseVerificationError::StaleFence,
        AdapterError::SkillUpgradeRefused(..) => PauseVerificationError::SkillUpgradeRefused,
        AdapterError::OperationIdentityConflict(..) => {
            PauseVerificationError::OperationIdentityConflict
        }
        AdapterError::RuntimeLedgerHold(..) => PauseVerificationError::RuntimeLedgerHold,
        AdapterError::RuntimeStartupHold(..) => PauseVerificationError::RuntimeStartupHold,
        AdapterError::AtCapacity(..) => PauseVerificationError::AtCapacity,
        AdapterError::TransactionCleanupCapacityExhausted => {
            PauseVerificationError::TransactionCleanupCapacityExhausted
        }
        AdapterError::RuntimeCapacity(..) => PauseVerificationError::RuntimeCapacity,
        AdapterError::Unsupported(..) => PauseVerificationError::Unsupported,
        AdapterError::RuntimeContractMismatch(..) => {
            PauseVerificationError::RuntimeContractMismatch
        }
        AdapterError::RuntimeTargetStartupExited(..) => {
            PauseVerificationError::RuntimeTargetStartupExited
        }
    }
}

impl<'a> PauseEffects<'a> {
    // formal: blocked — Preserve Home failure ahead of stale custody before reading the permit and roster. | async Store and provider ports | pause_suspend_source, pause_suspend_eligibility and pause_prepare_plan preserve the first source, Home, generation, request or observed permit/roster error. The existing tokio::try_join! still polls both reads and yields its first observed failure. | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::provider_replay_tests::registered_pause_reconciles_suspend_without_the_original_receiver
    async fn prepare_suspend(&self) -> std::result::Result<PauseInputs<'a>, RetainedEffectError> {
        let sandbox = self.sandbox;
        let ctx = self.ctx;
        let (runtime, home) =
            pause_suspend_source(sandbox.runtime.as_ref(), sandbox.retained_home_recovery())
                .map_err(|missing| {
                    let message = match missing {
                        PauseSuspendSourceError::MissingRuntime => "Op 6 runtime binding is absent",
                        PauseSuspendSourceError::MissingHome => "Op 6 retained home is absent",
                    };
                    AdapterError::Rejected(message.into())
                })?;
        pause_suspend_eligibility(
            home.validate_for(sandbox),
            runtime.provision_generation,
            ctx.runtime_generation,
        )
        .map_err(|failure| match failure {
            PauseSuspendError::Home(error) => {
                RetainedEffectError::from(AdapterError::Rejected(error.to_string()))
            }
            PauseSuspendError::CustodyLost => RetainedEffectError::CustodyLost,
        })?;
        let request = retained_runtime_request(sandbox, runtime, &self.worker.config.deployment_id)
            .map_err(RetainedEffectError::from);
        let adoption = match pause_prepare_plan::<
            _,
            layer3_adapter::RuntimeTransitionPermit,
            Vec<layer2_core::sandbox::Agent>,
            _,
        >(request, None)
        {
            PausePreparation::ReadPermitAndRoster(request) => request,
            PausePreparation::Refuse(error) => return Err(error),
            PausePreparation::Prepared { .. } => unreachable!("no permit or roster has been read"),
        };
        let joined = tokio::try_join!(
            self.worker.retained_transition_permit(
                self.store,
                ctx,
                sandbox,
                &adoption,
                layer3_adapter::RuntimeTransitionAction::Suspend,
                "pause.suspend",
            ),
            async {
                self.worker
                    .lifecycle_agents(sandbox)
                    .await
                    .map_err(|error| {
                        RetainedEffectError::from(AdapterError::Unavailable(error.to_string()))
                    })
            },
        );
        match pause_prepare_plan(Ok(adoption), Some(joined)) {
            PausePreparation::Prepared {
                request,
                permit,
                agents,
            } => Ok(PauseInputs {
                runtime,
                home_identity: &home.home_identity,
                adoption: request,
                permit,
                agents,
            }),
            PausePreparation::Refuse(error) => Err(error),
            PausePreparation::ReadPermitAndRoster(_) => {
                unreachable!("both reads returned an observation")
            }
        }
    }
}

fn pause_observation<'a>(sandbox: &'a Sandbox, ctx: &'a OperationContext) -> PauseObservation<'a> {
    PauseObservation {
        resource: &ctx.resource,
        claimed_id: ctx.sandbox_id.as_str(),
        observed_id: sandbox.id.as_str(),
        kind: ctx.lease.op_kind,
        phase: ctx.lease.phase,
        status: sandbox.status,
    }
}

// formal: no decision — Return the existing one-second retry interval.
fn pause_retry_delay() -> std::time::Duration {
    std::time::Duration::from_secs(1)
}

impl SandboxWorker {
    // formal: blocked — Use the exact Store read outcome before invoking the retained Suspend port. | MongoDB and async provider ports | cma_operation_runner::fenced_timeout::pause_rules::pause_snapshot_read qualifies the actual Store result before the Suspend port runs. | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::provider_replay_tests::registered_pause_reconciles_suspend_without_the_original_receiver
    pub(in crate::sandbox) async fn execute_retained_pause(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> std::result::Result<RetainedPauseReceipt, PhaseBError> {
        let observed = store.get_sandbox(&ctx.sandbox_id).await;
        let sandbox = pause_snapshot_read(observed, pause_retry_delay())?;
        suspend_retained(&PauseEffects {
            worker: self,
            store,
            sandbox: &sandbox,
            ctx,
        })
        .await
    }

    // formal: blocked — Publish the qualified receipt and record confirmation only on a committed or replayed write. | async MongoDB write | The receipt reaches prepare_publication under the existing write guard; Confirmed::confirms_retry selects the trace from the original outcome. | sandbox::worker_tests::lifecycle_queue_tests::pause_worker_stack_tests::pause_waits_for_pod_absence_and_keeps_bound_home_on_two_mib_workers
    pub(in crate::sandbox) async fn publish_admitted_pause(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        receipt: RetainedPauseReceipt,
        at: &str,
    ) -> std::result::Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use layer2_core::sandbox::store::SandboxStoreError;
        let proof_sha256 = crate::store::agent_receiver_pause::pause_receipt_sha256(
            &receipt.runtime,
            &receipt.home_identity,
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let outcome = store
            .publish_retained_pause(ctx, &proof_sha256, |current| {
                receipt.prepare_publication(current, at)
            })
            .await?;
        if outcome.confirms_retry() {
            tracing::info!(
                sandbox_id = %ctx.sandbox_id,
                operation_id = %ctx.lease.op_id,
                fence = ctx.lease.op_fence,
                receipt_sha256 = %proof_sha256,
                "Pause publication confirmed"
            );
        }
        Ok(outcome)
    }

    /// Op 6 can restore Active only after the DB closes dispatch and the
    /// provider confirms the original boot can still serve.
    // formal: blocked — Apply the observed Pause action before reading the retained permit and checking physical finality. | MongoDB and async provider ports | The ordered cancellation source, permit, provider closure and serving-status rules select each subsequent action. | sandbox::worker_tests::lifecycle_queue_tests::pause_worker_stack_tests::cancel_pause_reuses_live_runtime_after_restart_on_two_mib_workers
    pub(in crate::sandbox) async fn fence_retained_pause_for_cancellation(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> Result<Option<crate::sandbox::worker::fenced_timeout::QuiescenceProof>> {
        use crate::sandbox::worker::fenced_timeout::{
            QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        };

        let binding = match pause_cancel_source(
            ctx,
            sandbox.id.as_str(),
            sandbox.status,
            sandbox.runtime.as_ref(),
        ) {
            PauseCancellationSource::NoAction => return Ok(None),
            PauseCancellationSource::ChangedRuntime => {
                return Err(AdapterError::Rejected(
                    "Op 6 original runtime changed".into(),
                ))
            }
            PauseCancellationSource::Fence(binding) => binding,
        };
        let request = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let adapter = self.dependencies.adapter.as_ref();
        let observed_permit = store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?;
        let Some((handle, status)) = confirm_retained_cancellation(
            observed_permit,
            |permit| async move {
                if let PauseCancellationInspection::Wait = pause_cancellation_after_fence(
                    super::home_recovery::provider_replay_authorized(ctx, &permit),
                )? {
                    return Ok(false);
                }
                adapter.fence_runtime_transition(&request, &permit).await?;
                Ok(true)
            },
            || async {
                crate::sandbox::runtime_attachment::inspect_bound_runtime(
                    adapter,
                    sandbox,
                    &self.config.deployment_id,
                )
                .await
                .map(Some)
            },
        )
        .await?
        else {
            return Ok(None);
        };
        let observed = status.as_ref().map(|status| PauseServingStatus {
            observed: status,
            installed: status.installation_ready,
            credentials_ready: status.credential_ready,
            restore_pending: status.restore_pending,
        });
        let Some(status) = pause_serving_status(observed) else {
            return Ok(None);
        };
        Ok(QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::RetainedRuntime {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().to_string(),
                    runtime_generation: status.generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch: ctx.owner_epoch,
                },
                runtime_id: handle.0,
                boot_id: status.boot_id.clone(),
                home_identity: status.home_identity.clone(),
                suspend_dispatch_closed: true,
                original_runtime_ready: true,
            },
        ))
    }

    pub(in crate::sandbox) async fn publish_cancelled_retained_pause(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: crate::sandbox::worker::fenced_timeout::QuiescenceProof,
        cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
        at: &str,
    ) -> std::result::Result<Confirmed<()>, layer2_core::sandbox::store::SandboxStoreError> {
        store
            .publish_retained_pause_cancellation(ctx, proof, cause, at, |current| {
                cancelled_pause_snapshot(current, ctx, at)
            })
            .await
    }
}

// formal: blocked — Check the locked snapshot against the exact original runtime before the existing transition. | cross-crate transition | pause_cancellation_snapshot_matches qualifies the actual locked Sandbox and parsed clock, then pause_cancel_transition returns the exact successor revision and status. | sandbox::worker_tests::lifecycle_queue_tests::pause_worker_stack_tests::cancel_pause_reuses_live_runtime_after_restart_on_two_mib_workers
pub(in crate::sandbox) fn cancelled_pause_snapshot(
    current: &Sandbox,
    ctx: &OperationContext,
    at: &str,
) -> std::result::Result<Sandbox, layer2_core::sandbox::store::SandboxStoreError> {
    use layer2_core::sandbox::store::SandboxStoreError;

    let observed = PauseCancellationSnapshot {
        sandbox: current.id.as_str(),
        status: current.status,
        runtime: current
            .runtime
            .as_ref()
            .map(|runtime| PauseCancellationRuntime {
                id: &runtime.runtime_id,
                boot: runtime.boot_id.as_deref(),
                generation: runtime.provision_generation,
            }),
        home: current
            .retained_home_recovery()
            .map(|home| home.home_identity.as_str()),
    };
    if !pause_cancellation_snapshot_matches(
        ctx.sandbox_id.as_str(),
        ctx.runtime_generation,
        &ctx.quiescence_target,
        &observed,
        layer2_core::seconds_from_rfc3339(at),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let (revision, status) = pause_cancel_transition(current.revision)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let mut next = current.clone();
    next.lifecycle.home_recovery = None;
    next.lifecycle.paused_notice = None;
    next.status = status;
    next.failure = None;
    next.updated_at = at.to_owned();
    next.revision = revision;
    next.validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::SandboxStoreError;

    #[test]
    fn pause_verification_preserves_the_retained_error_routes() {
        use layer3_adapter::agent_sandbox::NativeClaimGuardReason;

        for error in [
            AdapterError::StaleFence { current_fence: 19 },
            AdapterError::InputAuthorityUnavailable("not yet".into()),
            AdapterError::Unavailable("provider unavailable".into()),
            AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending),
            AdapterError::TransactionCleanupCapacityExhausted,
            AdapterError::AccessRevoked,
            AdapterError::AtCapacity("provider capacity".into()),
            AdapterError::Rejected("wrong retained Home".into()),
        ] {
            let original = RetainedEffectError::from(error.clone()).phase_b();
            let routed: std::result::Result<(&str, &str), PhaseBError> = pause_verify_suspended(
                Err(pause_verification_error(error)),
                "original runtime",
                "original Home",
                pause_retry_delay(),
            );
            assert_eq!(routed, Err(original));
        }
    }

    #[test]
    fn forward_pause_publication_refuses_a_changed_runtime_binding() {
        let active = MongoSandboxStore::retained_pause_fixture_sandbox();
        let at = "2026-09-06T00:00:20Z";
        let now_ms = i64::try_from(layer2_core::seconds_from_rfc3339(at).unwrap()).unwrap() * 1_000;
        let lease = ActiveOpLease::successor(
            active.operation_lease(),
            "receipt-pause".into(),
            MajorOpKind::PauseSandbox,
            "fixture-member".into(),
            now_ms,
        )
        .unwrap();
        let mut current = active;
        current.begin_pause(at.into(), None, lease).unwrap();
        let runtime = current.runtime.as_ref().unwrap().clone();
        let home = current
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone();
        let receipt = |runtime| RetainedPauseReceipt {
            runtime,
            home_identity: home.clone(),
        };

        let paused = receipt(runtime.clone())
            .prepare_publication(&current, at)
            .unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        assert_eq!(
            paused.lifecycle.suspended_runtime.as_deref(),
            Some(&runtime)
        );
        assert!(paused.runtime.is_none());

        for changed in [
            layer2_core::sandbox::RuntimeBinding {
                runtime_version: "different-image".into(),
                ..runtime.clone()
            },
            layer2_core::sandbox::RuntimeBinding {
                bound_at: "2026-09-05T00:00:01Z".into(),
                ..runtime.clone()
            },
        ] {
            assert_ne!(&changed, &runtime);
            assert_eq!(
                receipt(changed).prepare_publication(&current, at),
                Err(SandboxStoreError::Conflict)
            );
        }
        assert_eq!(
            receipt(runtime).prepare_publication(&current, "invalid"),
            Err(SandboxStoreError::Conflict)
        );
    }
}
