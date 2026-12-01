//! Sandbox lifecycle orchestration below the public API boundary.

pub(crate) mod agent_process_proof;
mod agent_scheduler;
mod agent_skills;
mod agent_worker;
pub(crate) use agent_worker::support::lifecycle_failure::AgentStartupWrites;
mod capacity_scheduler;
#[allow(
    dead_code,
    reason = "cleanup request seal awaits effect and restore integration"
)]
mod checkpoint_maintenance;
#[cfg(test)]
pub(crate) use checkpoint_maintenance::{
    ExportDependencies, OfflineSnapshotExport, SnapshotExportStore,
};
mod composition;
mod credential;
pub(crate) mod funding;
mod lifecycle_failure;
pub(crate) use lifecycle_failure::{discovery_batch_id, OWNED_AGENT_DISCOVERY_DEADLINE};
pub(crate) mod ownership_retry_hint;
pub(crate) use credential::owner_tokens::ServiceAccessOwnerTokens;
mod home;
mod home_native;
mod live_agent_stopper;
mod live_agents;
pub(crate) mod native_prepared;
mod policy;
mod provenance_backfill;
pub(crate) use provenance_backfill::AgentProvenanceBackfill;
mod model_request_budget;
pub(crate) mod native_retire;
mod reconciliation;
pub(crate) mod retained_recovery;
pub(crate) mod retained_runtime_service;
pub(crate) mod runtime_attachment;
mod runtime_mapping;
mod scheduler;
mod stale_turn_reconciliation;
#[cfg(test)]
pub(crate) use stale_turn_reconciliation::assert_partial_does_not_request_stop;
mod suggestion_worker;
pub(crate) mod suggestions;
mod title_budget;
mod title_scheduler;
mod title_worker;
pub(crate) mod titles;
pub(crate) mod turn_timeout_worker;
mod unavailable_credentials;
pub(crate) mod unpublished_recovery;
mod warmup;
pub(crate) mod work_retry;
pub(crate) mod worker;
mod workspace_worker;

pub(crate) use agent_skills::OrnnAgentSkillResolver;
pub(crate) use composition::{
    SandboxLifecycleComposition, SandboxLifecycleConfig, SandboxLifecycleDependencies,
};
pub(crate) use credential::{
    CredentialCustodyError, CredentialError, CredentialIssuance, CredentialMaterial,
    CredentialRevocation, IssuanceIdentity, IssuanceObservation, IssuanceState,
    ManagedSandboxCredentials, OwnerTokenSource, SandboxCredentialController,
    SandboxCredentialCustody,
};
#[cfg(test)]
pub(crate) use live_agents::record_update_for_test;
pub(crate) use live_agents::{LiveAgentRegistry, LiveAgentTarget};
#[cfg(test)]
pub(crate) use model_request_budget::tests::assert_metered_auxiliary_refusal;
#[cfg(test)]
pub(crate) use model_request_budget::tests::durable_http::{auxiliary_request, AuxiliaryKind};
pub(crate) use policy::LiveSandboxPolicy;
pub(crate) use runtime_mapping::{runtime_capabilities, runtime_options};
pub(crate) use title_worker::PlatformTitleEndpoint;
#[cfg(test)]
pub(crate) use title_worker::{scheduled_title_fixture, start_title_scheduler};
pub(crate) use unavailable_credentials::UnavailableSandboxCredentials;

#[cfg(test)]
pub(crate) use reconciliation::SandboxReconciler;
#[cfg(test)]
#[cfg(test)]
mod agent_worker_tests;
#[cfg(test)]
mod worker_tests;
#[cfg(test)]
pub(crate) use runtime_mapping::sandbox_spec;
#[cfg(test)]
pub(crate) use worker_tests::exercise_native_retirement_finality;
#[cfg(test)]
pub(crate) use worker_tests::exercise_runtime_update_reopen_http;
#[cfg(test)]
pub(crate) use worker_tests::{restart_retirement_capture_fixture, restart_retirement_fixture};
#[cfg(test)]
pub(crate) use worker_tests::{
    seed_sandbox_profile_with_capacity, ActionLog, AgentStopRecorder, MemoryCredentials,
    WorkspaceRecorder,
};

pub(crate) mod legacy_credentials;

#[cfg(test)]
pub(crate) mod binding_lifecycle_test_support {
    pub(crate) use super::agent_skills::EmptyAgentSkillResolver;
    pub(crate) use super::agent_worker::connection_output::drain_for_test as drain_connection_output;
    pub(crate) use super::agent_worker::{
        AgentWorker, AgentWorkerConfig, AgentWorkerDependencies, ConnectionSweep,
    };
    pub(crate) use super::agent_worker::{
        CapacityRecoveryReconnect, ReconnectAction, RecoveryReconnect,
    };
    pub(crate) use super::live_agent_stopper::DurableLiveAgentStopper;
    pub(crate) use super::live_agents::{
        spawn_update_task, DurableAgentConnectionLossHandler, LiveAgentAttachmentIdentity,
        LiveAgentConnectionLossHandler,
    };
    pub(crate) use super::worker::lifecycle::reopen_output::drain as drain_reopen_output;
    pub(crate) use super::workspace_worker::{
        DurableProfileWorkspaceProvisioner, WorkspaceWorker, WorkspaceWorkerConfig,
        WorkspaceWorkerDependencies,
    };
}

mod scoped_sandbox_effects {
    use std::{
        sync::{Arc, Weak},
        time::{SystemTime, UNIX_EPOCH},
    };

    use layer2_core::{
        agent_ownership::WorkScope,
        sandbox::{
            lifecycle::MajorOpKind,
            store::{SandboxStore, SandboxStoreError},
            Sandbox,
        },
    };

    use super::{
        credential::ManagedSandboxCredentials,
        worker::{
            credential_rotation::CredentialReceiverProof,
            execution::{CreatePath, SandboxOperationEffects},
            fenced_timeout::{
                Confirmed, ExecError, OperationContext, PhaseBError, QuiescenceProof, RollbackCause,
            },
            lifecycle::native_pause_revive::{
                RetainedPauseReceipt, RetainedReviveBatch, RetainedReviveRollback,
            },
            SandboxReceiverCustody, SandboxWorker,
        },
    };
    use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

    #[derive(Clone)]
    pub(super) struct SandboxReceiver(pub(super) Option<Arc<dyn SandboxReceiverCustody>>);

    #[async_trait::async_trait]
    impl SandboxReceiverCustody for SandboxReceiver {
        async fn confirm_epoch(
            &self,
            scope: &WorkScope<'_>,
            incumbent: &OperationContext,
        ) -> Result<Option<u64>, SandboxStoreError> {
            match &self.0 {
                Some(receiver) => receiver.confirm_epoch(scope, incumbent).await,
                None => Ok(None),
            }
        }

        async fn confirm_active_credential_receiver(
            &self,
            scope: &WorkScope<'_>,
            sandbox: &Sandbox,
            owner_epoch: u64,
        ) -> Result<Option<CredentialReceiverProof>, SandboxStoreError> {
            match &self.0 {
                Some(receiver) => {
                    receiver
                        .confirm_active_credential_receiver(scope, sandbox, owner_epoch)
                        .await
                }
                None => Ok(None),
            }
        }
    }

    pub(super) struct RetainedSandboxEffects {
        // The Sandbox worker owns this registration.
        pub(super) worker: Weak<SandboxWorker>,
        pub(super) store: Arc<MongoSandboxStore>,
        pub(super) managed_credentials: Option<Arc<ManagedSandboxCredentials>>,
        pub(super) credential_store: Arc<MongoSandboxCredentialStore>,
        pub(super) receiver: SandboxReceiver,
    }

    impl RetainedSandboxEffects {
        fn worker(&self) -> Result<Arc<SandboxWorker>, SandboxStoreError> {
            self.worker
                .upgrade()
                .ok_or_else(|| SandboxStoreError::Unavailable("Sandbox worker has drained".into()))
        }
    }

    pub(super) enum RetainedReceipt {
        Pause(RetainedPauseReceipt),
        Revive(Box<RetainedReviveBatch>),
    }

    pub(super) enum RetainedRollbackReceipt {
        Pause,
        Revive(Box<RetainedReviveRollback>),
    }

    #[async_trait::async_trait]
    impl SandboxOperationEffects for RetainedSandboxEffects {
        type Receipt = RetainedReceipt;
        type RollbackReceipt = RetainedRollbackReceipt;

        fn supports_operation(&self, kind: MajorOpKind) -> bool {
            self.receiver.0.is_some()
                && match kind {
                    MajorOpKind::PauseSandbox => true,
                    MajorOpKind::ReviveSandbox => self.managed_credentials.is_some(),
                    _ => false,
                }
        }

        async fn create(
            &self,
            _ctx: &OperationContext,
            _path: CreatePath,
        ) -> Result<Self::Receipt, PhaseBError> {
            Err(PhaseBError::CustodyLost)
        }

        async fn pause(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
            self.worker()
                .map_err(|_| PhaseBError::CustodyLost)?
                .execute_retained_pause(&self.store, ctx)
                .await
                .map(RetainedReceipt::Pause)
        }

        async fn revive(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
            let managed = self
                .managed_credentials
                .as_deref()
                .ok_or(PhaseBError::CustodyLost)?;
            self.worker()
                .map_err(|_| PhaseBError::CustodyLost)?
                .execute_retained_revive(&self.store, ctx, managed, &self.credential_store)
                .await
                .map(|receipt| RetainedReceipt::Revive(Box::new(receipt)))
        }

        async fn update_image(
            &self,
            _ctx: &OperationContext,
        ) -> Result<Self::Receipt, PhaseBError> {
            Err(PhaseBError::CustodyLost)
        }

        async fn resume_retirement(
            &self,
            _ctx: &OperationContext,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            Err(SandboxStoreError::InvalidTransaction(
                "Retirement uses the sealed Sandbox sweep",
            ))
        }

        async fn fence_and_confirm(
            &self,
            ctx: &OperationContext,
        ) -> Result<Option<(QuiescenceProof, Self::RollbackReceipt)>, ExecError> {
            let Some(sandbox) = self.store.get_sandbox(&ctx.sandbox_id).await? else {
                return Ok(None);
            };
            let worker = self.worker()?;
            let unavailable = |_| {
                SandboxStoreError::Unavailable(
                    "retained runtime rollback confirmation failed".into(),
                )
            };
            Ok(match ctx.lease.op_kind {
                MajorOpKind::PauseSandbox => worker
                    .fence_retained_pause_for_cancellation(&self.store, ctx, &sandbox)
                    .await
                    .map_err(unavailable)?
                    .map(|proof| (proof, RetainedRollbackReceipt::Pause)),
                MajorOpKind::ReviveSandbox => worker
                    .fence_retained_revive_for_rollback(&self.store, ctx, &sandbox)
                    .await
                    .map_err(unavailable)?
                    .and_then(|receipt| {
                        receipt.quiescence_proof(ctx).map(|proof| {
                            (proof, RetainedRollbackReceipt::Revive(Box::new(receipt)))
                        })
                    }),
                _ => None,
            })
        }

        async fn commit_phase_c(
            &self,
            ctx: &OperationContext,
            receipt: Self::Receipt,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            let now = SystemTime::now();
            let at = layer2_core::rfc3339_at(now);
            match (ctx.lease.op_kind, receipt) {
                (MajorOpKind::PauseSandbox, RetainedReceipt::Pause(receipt)) => {
                    self.worker()?
                        .publish_admitted_pause(&self.store, ctx, receipt, &at)
                        .await
                }
                (MajorOpKind::ReviveSandbox, RetainedReceipt::Revive(receipt)) => {
                    let now_ms = now
                        .duration_since(UNIX_EPOCH)
                        .ok()
                        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
                        .ok_or(SandboxStoreError::InvalidTransaction(
                            "invalid publication time",
                        ))?;
                    receipt.publish(&self.store, ctx, now_ms, &at).await
                }
                _ => Err(SandboxStoreError::InvalidTransaction(
                    "receipt does not match the admitted Sandbox operation",
                )),
            }
        }

        async fn commit_phase_r(
            &self,
            ctx: &OperationContext,
            proof: QuiescenceProof,
            receipt: Self::RollbackReceipt,
            cause: RollbackCause,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            let at = layer2_core::now_rfc3339();
            match (ctx.lease.op_kind, receipt) {
                (MajorOpKind::PauseSandbox, RetainedRollbackReceipt::Pause) => {
                    self.worker()?
                        .publish_cancelled_retained_pause(&self.store, ctx, proof, cause, &at)
                        .await
                }
                (MajorOpKind::ReviveSandbox, RetainedRollbackReceipt::Revive(receipt)) => {
                    receipt
                        .publish(&self.store, &self.credential_store, ctx, cause, &at)
                        .await
                }
                _ => Err(SandboxStoreError::InvalidTransaction(
                    "rollback receipt does not match the admitted Sandbox operation",
                )),
            }
        }
    }
}

mod deferred_agent_operations {
    use std::{collections::BTreeSet, time::SystemTime};

    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
    use layer2_core::{
        sandbox::store::{AgentStartupReady, SandboxStoreError},
        AgentId,
    };

    use crate::sandbox::{
        agent_worker::{
            support::effects::{AgentOperationClaim, ScopedAgentConnections, ScopedAgentControls},
            ConnectionSweep,
        },
        worker::fenced_timeout::{Confirmed, ExecError, Outcome},
    };

    pub(super) struct DeferredAgentOperations;

    #[async_trait::async_trait]
    impl ScopedAgentControls for DeferredAgentOperations {
        async fn due_control_in(
            &self,
            _scope: &WorkScope<'_>,
            _now: SystemTime,
            _limit: u16,
            _receiver_holds: &BTreeSet<AgentId>,
        ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
            Ok(Vec::new())
        }

        async fn claim_control_in(
            &self,
            _scope: &WorkScope<'_>,
            _candidate: &ScopedCandidate<AgentId>,
            _now: SystemTime,
            _workspace_wait_revision: Option<u64>,
        ) -> Result<Option<AgentOperationClaim>, SandboxStoreError> {
            Ok(None)
        }

        async fn confirm_claim(
            &self,
            _claim: &AgentOperationClaim,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            Err(SandboxStoreError::InvalidTransaction(
                "Scoped Agent controls are deferred",
            ))
        }

        async fn run_control(&self, _claim: &AgentOperationClaim) -> Result<Outcome, ExecError> {
            Err(SandboxStoreError::InvalidTransaction("Scoped Agent controls are deferred").into())
        }
    }

    #[async_trait::async_trait]
    impl ScopedAgentConnections for DeferredAgentOperations {
        async fn reconcile_in(
            &self,
            _scope: &WorkScope<'_>,
            _now: SystemTime,
        ) -> Result<usize, SandboxStoreError> {
            Ok(0)
        }

        async fn reconcile_slice_in(
            &self,
            _scope: &WorkScope<'_>,
            _now: SystemTime,
            _sweep: &mut ConnectionSweep,
        ) -> Result<bool, SandboxStoreError> {
            Ok(true)
        }

        async fn attach_ready(
            &self,
            _claim: &AgentOperationClaim,
            _receipt: &AgentStartupReady,
        ) -> Result<(), SandboxStoreError> {
            // Phase C has already committed Ready. C3f owns attachment and wake.
            Ok(())
        }
    }
}
