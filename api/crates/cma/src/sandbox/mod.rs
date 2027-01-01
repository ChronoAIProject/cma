//! Sandbox lifecycle orchestration below the public API boundary.

pub(crate) mod agent_process_proof {
    pub(crate) use super::live_agent_stopper::DurableAgentControlReceipt;
    pub(crate) use crate::store::RestartObservation;
    #[cfg(test)]
    pub(super) use cma_sandbox_ops::agent_process_proof::parents_permit_close_proof;
    pub(crate) use cma_sandbox_ops::agent_process_proof::stop_matches_runtime;
    #[cfg(test)]
    pub(super) use cma_sandbox_ops::close_proof_purpose::CloseProofPurpose;
}
mod agent_scheduler;
#[path = "agent_skill_port.rs"]
mod agent_skills;
pub(crate) use agent_skills::validate_skill_selection;
mod agent_worker;
pub(crate) use agent_worker::support::lifecycle_failure::AgentStartupWrites;
#[path = "capacity_scheduler_port.rs"]
mod capacity_scheduler;
mod composition;
mod credential;
pub(crate) mod funding;
pub(crate) mod lifecycle_diagnostics;
use cma_sandbox_ops::lifecycle_failure;
pub(crate) use cma_sandbox_ops::ownership_retry_hint;
pub(crate) use cma_sandbox_ops::credential_owner_tokens::issuance_connection_ref;
pub(crate) use credential::ServiceAccessOwnerTokens;
pub(crate) use lifecycle_failure::{discovery_batch_id, OWNED_AGENT_DISCOVERY_DEADLINE};
mod home;
use cma_sandbox_ops::native_home_progress as home_native;
use cma_sandbox_ops::live_agent_stopper;
mod live_agents;
mod native_image_update;
pub(crate) mod native_prepared;
use cma_sandbox_ops::policy;
#[path = "provenance_backfill_port.rs"]
mod provenance_backfill;
pub(crate) mod provision_pool_v2;
use cma_sandbox_ops::model_request_budget;
pub(crate) use provenance_backfill::AgentProvenanceBackfill;
#[cfg(test)]
mod model_request_budget_tests;
pub(crate) mod native_retire {
    pub(crate) use super::home::{
        mark_home_released, original_home_targets, original_native_runtime_id,
        retirement_home_intent, retirement_home_payload_covers,
    };
    pub(crate) use cma_sandbox_ops::native_retire::{
        classify_retirement_admission, retirement_time, terminal_agent, RetireAdmission,
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication, RetirementReceipt,
    };

    #[cfg(test)]
    include!("native_retire/fixture.rs");
}
mod receiver_incarnation {
    //! Supply the concrete reservation and fenced Store reads to Sandbox Ops.

    use crate::sandbox::worker::fenced_timeout::OperationContext;
    use crate::store::receiver_incarnation::ReceiverIncarnation;
    use crate::store::MongoSandboxStore;
    use cma_sandbox_ops::receiver_incarnation::{self, VerifiedReviveCustody};
    use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError};
    use layer3_adapter::{RuntimeHandle, RuntimeStatus, SandboxAdapter};

    // formal: core — Forward the original authenticated observation and private reservation to the receiver binding driver. | cma_sandbox_ops::receiver_incarnation::bind_verified_receiver
    pub(super) async fn bind_verified_receiver(
        store: &MongoSandboxStore,
        adapter: &dyn SandboxAdapter,
        ctx: &OperationContext,
        reservation: &ReceiverIncarnation,
        handle: &RuntimeHandle,
        observed: &RuntimeStatus,
    ) -> Result<OperationContext, SandboxStoreError> {
        receiver_incarnation::bind_verified_receiver(
            adapter,
            ctx,
            reservation.is_bound(),
            handle,
            observed,
            |receiver, watermark| async move {
                let owner = store
                    .bind_receiver_incarnation(
                        ctx,
                        reservation,
                        handle.as_str(),
                        &receiver,
                        watermark.as_ref(),
                    )
                    .await?;
                Ok(owner.epoch)
            },
            async {
                store
                    .read_admitted_sandbox_operation(
                        &ctx.sandbox_id,
                        layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str()),
                    )
                    .await
            },
        )
        .await
    }

    // formal: core — Pass the original clock sample and supply the same lazy server-clock and lease fallback. | cma_sandbox_ops::receiver_incarnation::verify_bound_revive_custody
    pub(super) async fn verify_bound_revive_custody(
        store: &MongoSandboxStore,
        bound: &OperationContext,
        initial_lease: &ActiveOpLease,
        clock_sample_ms: i64,
        clock_started: tokio::time::Instant,
    ) -> Result<Option<VerifiedReviveCustody>, SandboxStoreError> {
        receiver_incarnation::verify_bound_revive_custody(
            bound,
            initial_lease,
            clock_sample_ms,
            clock_started,
            async { store.sandbox_phases("reviving").server_time_ms().await },
            store.read_retained_revive_lease(bound),
        )
        .await
    }
}
mod reconciliation;
pub(crate) use cma_sandbox_ops::retained_recovery;
pub(crate) mod retained_runtime_service;
pub(crate) use cma_sandbox_ops::runtime_attachment;
use cma_sandbox_ops::runtime_mapping;
mod scheduler;
pub(crate) use scheduler::RetryWake;
mod stale_turn_reconciliation;
#[cfg(test)]
pub(crate) use stale_turn_reconciliation::assert_unsealed_probe;
#[cfg(test)]
mod suggestion_worker_tests;
pub(crate) use cma_sandbox_ops::suggestions;
mod title_worker;
pub(crate) use cma_sandbox_ops::titles;
#[path = "turn_timeout_ports.rs"]
pub(crate) mod turn_timeout_worker;
pub(crate) mod unpublished_recovery {
    pub(crate) use cma_sandbox_ops::unpublished_recovery::UnpublishedRuntimeRecovery;
    #[cfg(test)]
    pub(crate) use cma_sandbox_ops::unpublished_recovery_source::verify_source;
}
pub(crate) use cma_sandbox_ops::work_retry;
pub(crate) mod worker;
mod workspace_worker;

pub(crate) use agent_skills::OrnnAgentSkillResolver;
pub(crate) use composition::{
    SandboxLifecycleComposition, SandboxLifecycleConfig, SandboxLifecycleDependencies,
};
#[cfg(test)]
pub(crate) use credential::tests::issue_access_fixture_key;
#[cfg(test)]
pub(crate) use credential::IssuanceObservation;
#[cfg(test)]
pub(crate) use credential::RetirementAuthorityObservation;
pub(crate) use credential::{
    CredentialCustodyError, CredentialError, CredentialIssuance, CredentialMaterial,
    CredentialRevocation, IssuanceIdentity, IssuanceState, ManagedSandboxCredentials,
    LegacySandboxCredentials, OwnerTokenSource, SandboxCredentialController, SandboxCredentialCustody,
};
#[cfg(test)]
pub(crate) use live_agents::record_update_for_test;
pub(crate) use live_agents::{LiveAgentRegistry, LiveAgentTarget};
#[cfg(test)]
pub(crate) use model_request_budget_tests::assert_metered_auxiliary_refusal;
#[cfg(test)]
pub(crate) use model_request_budget_tests::durable_http::{auxiliary_request, AuxiliaryKind};
pub(crate) use policy::LiveSandboxPolicy;
pub(crate) use runtime_mapping::{runtime_capabilities, runtime_options};
pub(crate) use title_worker::PlatformTitleEndpoint;
#[cfg(test)]
pub(crate) use title_worker::{scheduled_title_fixture, start_title_scheduler};
pub(crate) use cma_sandbox_ops::unavailable_credentials::UnavailableSandboxCredentials;

#[cfg(test)]
pub(crate) mod prepared_create_replay_test_support {
    use super::agent_worker::prepared_replay::transfer_fixture::PreparedTransferFixture;
    use super::worker::fenced_timeout::{constructed, OperationContext};
    use super::worker::native_create::PreparedCreateReceipt;
    use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
    use std::sync::Arc;

    pub(crate) struct ExecutedCreate {
        pub(crate) database: mongodb::Database,
        pub(crate) store: Arc<MongoSandboxStore>,
        pub(crate) custody: Arc<MongoSandboxCredentialStore>,
        pub(crate) operation: OperationContext,
        pub(crate) receipt: PreparedCreateReceipt,
        pub(crate) at: String,
    }

    impl ExecutedCreate {
        pub(crate) fn receipt(&self) -> PreparedCreateReceipt {
            PreparedCreateReceipt {
                parent: self.receipt.parent.clone(),
                lineage: self.receipt.lineage.clone(),
                credential: self.receipt.credential.clone(),
                resources: self.receipt.resources.clone(),
            }
        }

        pub(crate) async fn new() -> Self {
            // Each child future is built and boxed outside this frame.
            let fixture = constructed(PreparedTransferFixture::new).await;
            let receiver = fixture.receiver();
            let receipt = constructed(|| fixture.execute(receiver.clone()))
                .await
                .unwrap();
            assert_eq!(receipt.resources, fixture.result);
            assert_eq!(
                receiver.settled.lock().unwrap().as_ref(),
                Some(&receipt.resources)
            );
            let requests = receiver.requests.lock().unwrap();
            let [request] = requests.as_slice() else {
                panic!("expected one scoped PrepareAgentResources call");
            };
            assert_eq!(request.authority_fence, fixture.operation.lease.op_fence);
            assert_eq!(request.request.rt_op_id, receipt.resources.receipt.rt_op_id);
            assert_eq!(
                request.request.conversation_id,
                receipt.resources.receipt.conversation_id
            );
            Self {
                database: fixture.database,
                store: fixture.store,
                custody: fixture.custody,
                operation: fixture.operation,
                receipt,
                at: fixture.at,
            }
        }
    }
}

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
pub(crate) use worker_tests::sealed_retirement_worker;

#[cfg(test)]
pub(crate) mod binding_lifecycle_test_support {
    use std::sync::Arc;

    use super::agent_worker::support::effects::ScopedAgentOperations;
    use crate::store::MongoSandboxStore;

    pub(crate) use super::agent_skills::EmptyAgentSkillResolver;
    pub(crate) use super::agent_worker::{
        AgentWorker, AgentWorkerConfig, AgentWorkerDependencies, ConnectionSweep,
    };
    pub(crate) use super::agent_worker::{
        CapacityRecoveryReconnect, ReconnectAction, RecoveryReconnect,
    };
    pub(crate) use super::live_agents::{
        spawn_update_task, DurableAgentConnectionLossHandler, LiveAgentAttachmentIdentity,
        LiveAgentConnectionLossHandler, OnDemandAttachments,
    };
    pub(crate) use cma_sandbox_ops::worker::lifecycle::reopen_output::drain as drain_reopen_output;
    pub(crate) use super::workspace_worker::{
        DurableProfileWorkspaceProvisioner, WorkspaceWorker, WorkspaceWorkerConfig,
        WorkspaceWorkerDependencies,
    };

    pub(crate) fn install_mongo_agent_operations(
        worker: &Arc<AgentWorker>,
        store: &Arc<MongoSandboxStore>,
    ) {
        worker
            .install_scoped_operations(
                ScopedAgentOperations {
                    controls: worker.mongo_controls(store.clone()),
                    connections: worker.scoped_connections(store.clone()),
                },
                store.scoped_agent_startup_writes().unwrap(),
                layer3_adapter::codex::CodexConfig::default(),
            )
            .unwrap();
    }
}

#[path = "scoped_sandbox_effect_ports.rs"]
mod scoped_sandbox_effects;
