//! Periodic bounded discovery and cancellable, renewable worker claims.
use super::*;
use crate::sandbox::lifecycle_diagnostics::{End, Operation};
use crate::store::{LifecycleRecord, LifecycleTakeover, DISCOVERY_BATCH, HEARTBEAT};
use cma_sandbox_ops::lifecycle_route_rules::{lifecycle_routing_effect, LifecycleRoutingEffect};
use cma_sandbox_ops::lifecycle_worker_claim_rules::{
    worker_creation_fence, worker_fresh_sandbox, WorkerCreationFence,
};
use cma_sandbox_ops::lifecycle_worker_discovery::run_lifecycle_discovery;
use cma_sandbox_ops::lifecycle_worker_readiness::{wait_for_worker_agent, WorkerReadyError};
use cma_sandbox_ops::lifecycle_worker_renewal::run_with_lifecycle_renewal;
use cma_sandbox_ops::lifecycle_worker_terminal::{
    settle_worker_failure, write_worker_terminal, WorkerFailureWritten,
};
use cma_sandbox_ops::lifecycle_worker_terminal_rules::{
    worker_outcome_route, WorkerFailureReceipt, WorkerOutcome, WorkerOutcomeRoute,
};
use futures_util::{stream, StreamExt};
use layer1_public::rest::{creation_outcomes::RefusalCode, AgentLifecycleFailure};
use layer2_core::sandbox::store::CreationFence;

pub(super) const PREPARATION_FAILED: &str = "Agent runtime preparation failed";

#[cfg(test)]
pub(crate) async fn settle_connected_fixture(
    operations: &MongoAgentLifecycleStore,
    database: &mongodb::Database,
    id: &str,
) {
    use layer2_core::sandbox::{FixedSandboxCredentialPrerequisite, SandboxCredentialPrerequisite};
    use mongodb::bson::{doc, DateTime, Document};

    assert!(operations.claim(id).await.unwrap().is_none());
    let owner = SubjectId::new("owner");
    let services = [layer2_core::ServiceId::new("fixture-service")];
    assert!(FixedSandboxCredentialPrerequisite::SetupRequired
        .check_services(&owner, &services)
        .await
        .is_err());
    let rows = database.collection::<Document>("agent_lifecycle_operations");
    assert_eq!(
        rows.update_one(
            doc! { "_id": id, "status": "waiting_for_connection" },
            doc! { "$set": { "retry_at": DateTime::from_millis(0) } },
        )
        .await
        .unwrap()
        .matched_count,
        1
    );
    let claimed = operations.claim_connection_wait(id).await.unwrap().unwrap();
    assert_eq!(claimed.sandbox_id.as_deref(), Some("sbx_replay_fixture"));
    assert!(claimed.connection.is_none());
    assert!(operations
        .claim_connection_wait(id)
        .await
        .unwrap()
        .is_none());
    FixedSandboxCredentialPrerequisite::Ready
        .check_services(&owner, &services)
        .await
        .unwrap();
    operations
        .succeed(&claimed.lease().unwrap(), "fixture-agent")
        .await
        .unwrap();
}

impl InlineAgentLifecycle {
    // formal: blocked — Select original fenced or operation-only receipt before performing the matching writer. | MongoDB | write_worker_terminal | lifecycle_readiness::worker_terminal_effects_keep_cleanup_quota_and_receipt_order
    async fn record_terminal_failure(
        &self,
        owner: &SubjectId,
        lease: &LifecycleLease,
        fence: Option<&CreationFence>,
        message: &str,
        failure: Option<AgentLifecycleFailure>,
        code: RefusalCode,
    ) -> Result<(), layer2_core::StoreError> {
        write_worker_terminal(
            fence,
            code == RefusalCode::SandboxLimitReached,
            || self.operations.creation_terminal_settlement_enabled(),
            |fence| {
                self.operations.fail_fenced_creation(
                    owner,
                    lease,
                    fence,
                    message,
                    failure.clone(),
                    code,
                )
            },
            || {
                self.operations
                    .fail_with_metadata(lease, message, failure.clone(), code)
            },
        )
        .await
    }

    // formal: no decision — Clone the same lifecycle task scope.
    pub(crate) fn drain_handle(&self) -> LifecycleDrain {
        self.tasks.clone()
    }

    #[cfg(test)]
    pub(crate) async fn wait_for_fixture_worker(&self) {
        self.fixture_worker_finished.notified().await;
    }

    // formal: blocked — Spawn the original task, bounded takeover queue and semaphore receiver. | Tokio tasks and channel | lifecycle_readiness::worker_discovery_keeps_membership_and_pending_scan_order
    pub(crate) fn resume_pending(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let wake = Arc::clone(&self.creation_wake);
        let takeover_wake = Arc::clone(&self.takeover_wake);
        if !self.tasks.spawn(async move {
            let (send, receive) = tokio::sync::mpsc::channel(DISCOVERY_BATCH);
            let recover = stream::unfold(receive, |mut queue| async move {
                queue.recv().await.map(|claim| (claim, queue))
            })
            .for_each_concurrent(DISCOVERY_BATCH, |claim: LifecycleTakeover| {
                let weak = weak.clone();
                async move {
                    let Some(this) = weak.upgrade() else { return };
                    // These workers wait in semaphore order. A full local queue
                    // cannot discard proof of a terminated holder.
                    let Ok(_slot) = this.worker_slots.clone().acquire_owned().await else {
                        return;
                    };
                    this.report_worker(&claim.id, false, Some(&claim)).await;
                }
            });
            let discover = Self::discover_pending(weak.clone(), wake, takeover_wake, send);
            tokio::join!(recover, discover);
        }) {
            tracing::debug!("lifecycle discovery admission closed or locally full");
        }
    }

    // formal: blocked — Keep exact recovery and pending Store observations inside the original discovery wake schedule. | Store and queue | run_lifecycle_discovery | lifecycle_readiness::worker_discovery_keeps_membership_and_pending_scan_order
    async fn discover_pending(
        weak: Weak<Self>,
        wake: Arc<tokio::sync::Notify>,
        takeover_wake: Arc<tokio::sync::Notify>,
        send: tokio::sync::mpsc::Sender<LifecycleTakeover>,
    ) {
        run_lifecycle_discovery(
            || weak.upgrade(),
            &wake,
            &takeover_wake,
            |this| {
                let send = &send;
                async move {
                    match this.lost_lifecycle_claims().await {
                        Ok(claims) => {
                            for claim in claims {
                                if send.send(claim).await.is_err() {
                                    return false;
                                }
                            }
                        }
                        Err(error) => tracing::error!(%error, "Cannot discover Agent lifecycle takeover candidates"),
                    }
                    true
                }
            },
            |this| async move {
            match this.operations.pending().await {
                Ok(ids) => {
                    for id in ids {
                        this.spawn_worker(id);
                    }
                }
                Err(error) => {
                    tracing::error!(error = %error, "cannot discover Agent lifecycle operations")
                }
            }
            match this.operations.pending_connection_waits().await {
                Ok(ids) => {
                    for id in ids {
                        this.spawn_claimed_worker(id, true);
                    }
                }
                Err(error) => tracing::error!(%error, "cannot discover connection waits"),
            }
            },
        ).await;
    }

    // formal: blocked — Read the original authenticated Agent with the same readiness timeout. | Agent service | wait_for_worker_agent | lifecycle_readiness::worker_ready_wait_preserves_failure_timeout_and_original_status
    pub(super) async fn wait_for_agent_ready(
        &self,
        caller: &Caller,
        id: &AgentId,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        wait_for_worker_agent(|| async {
            self.agents
                .read(caller, id)
                .await
                .map(|agent| agent.status)
                .map_err(agent_error)
        })
        .await
        .map_err(|error| match error {
            WorkerReadyError::Refused(error) => error,
            WorkerReadyError::PreparationFailed => {
                AgentLifecycleProvisioningError::Conflict(PREPARATION_FAILED.into())
            }
            WorkerReadyError::TimedOut => AgentLifecycleProvisioningError::Unavailable,
        })
    }

    // formal: no decision — Forward ordinary admission to the existing worker slot.
    pub(super) fn spawn_worker(&self, operation_id: String) {
        self.spawn_claimed_worker(operation_id, false);
    }

    // formal: blocked — Acquire the original weak receiver and owned slot before spawning work. | Tokio task, Weak and semaphore | lifecycle_tasks::two_hundred_callers_share_one_bounded_task_set
    fn spawn_claimed_worker(&self, operation_id: String, connection_wait: bool) {
        let Some(this) = self.self_ref.get().and_then(Weak::upgrade) else {
            return;
        };
        let Ok(slot) = this.worker_slots.clone().try_acquire_owned() else {
            return;
        };
        if !self.tasks.spawn(async move {
            {
                let _slot = slot;
                this.report_worker(&operation_id, connection_wait, None)
                    .await;
            }
            #[cfg(test)]
            this.fixture_worker_finished.notify_one();
        }) {
            tracing::debug!("lifecycle worker deferred; durable operation remains discoverable");
        }
    }

    // formal: blocked — Report the original driver refusal to tracing. | original worker and tracing | lifecycle_readiness::worker_discovery_keeps_membership_and_pending_scan_order
    async fn report_worker(
        &self,
        operation_id: &str,
        connection_wait: bool,
        takeover: Option<&LifecycleTakeover>,
    ) {
        if let Err(error) = self
            .run_claimed(operation_id, connection_wait, takeover)
            .await
        {
            tracing::error!(operation = %operation_id, error = %error,
                "Agent lifecycle worker lost storage or claim; discovery will retry");
        }
    }

    #[cfg(test)]
    pub(super) async fn run_worker(
        &self,
        operation_id: &str,
    ) -> Result<(), layer2_core::StoreError> {
        self.run_claimed(operation_id, false, None).await
    }

    #[cfg(test)]
    pub(super) async fn recheck_connection(
        &self,
        operation_id: &str,
    ) -> Result<(), layer2_core::StoreError> {
        // The worker rechecks repository and Sandbox connection authority
        // through the normal preparation path before allocating anything.
        self.run_claimed(operation_id, true, None).await
    }

    // formal: blocked — Bind the original claimed record through current-member or takeover lookup before running it. | MongoDB | lifecycle_routing_effect | lifecycle_custody::takeover_uses_current_placement_and_original_claim
    async fn run_claimed(
        &self,
        operation_id: &str,
        connection_wait: bool,
        takeover: Option<&LifecycleTakeover>,
    ) -> Result<(), layer2_core::StoreError> {
        let record = match lifecycle_routing_effect(takeover) {
            LifecycleRoutingEffect::Scoped(previous) => self.take_over_lifecycle(previous).await?,
            LifecycleRoutingEffect::Unscoped => {
                self.operations
                    .claim_for_member(operation_id, self.lifecycle_member()?, connection_wait)
                    .await?
            }
        };
        match record {
            Some(record) => self.run_owned_lifecycle(record).await,
            None => Ok(()),
        }
    }

    // formal: blocked — Bind the original owner, durable lease, task and disposition to the Store. | MongoDB, renewal, and diagnostic effects | worker_creation_fence, worker_fresh_sandbox, worker_outcome_route, settle_worker_failure | lifecycle_readiness::worker_terminal_effects_keep_cleanup_quota_and_receipt_order
    async fn run_owned_lifecycle(
        &self,
        record: LifecycleRecord,
    ) -> Result<(), layer2_core::StoreError> {
        let lease = record.lease()?;
        let diagnostics = Operation::agent(&record, lease.diagnostic_fence());
        diagnostics.claimed();
        let creation_fence = record.creation_fence.clone().map(|mut fence| {
            fence.lifecycle_lease = Some((lease.id.clone(), lease.token.clone()));
            fence
        });
        let creation_fence = match worker_creation_fence(
            layer1_public::rest::creation_outcomes::is_covered_key(&record.key),
            creation_fence,
        ) {
            WorkerCreationFence::Legacy => None,
            WorkerCreationFence::CheckEpoch(fence) => {
                if !self.operations.supports_creation(&fence) {
                    return Err(layer2_core::StoreError::Unavailable(
                        "lifecycle creation epoch is unsupported".into(),
                    ));
                }
                Some(fence)
            }
            WorkerCreationFence::Malformed => {
                return Err(layer2_core::StoreError::Malformed(
                    "lifecycle creation fence is missing or unsupported".into(),
                ));
            }
        };
        let attempts = record.attempts;
        let canary_profiles = match record.verify_canary_worker() {
            Ok(profiles) => profiles,
            Err(error) => {
                self.record_terminal_failure(
                    &SubjectId::new(record.owner),
                    &lease,
                    creation_fence.as_ref(),
                    &error.to_string(),
                    None,
                    RefusalCode::CreationFailed,
                )
                .await?;
                diagnostics.finished(End::Failed);
                return Ok(());
            }
        };
        let quota_refusals = record.sandbox_quota_refusals;
        let fresh_sandbox = worker_fresh_sandbox(
            record.input.request.sandbox_id.is_some(),
            record.input.request.workspace_id.is_some(),
            record.sandbox_id.is_some(),
            record.agent_id.is_some(),
            canary_profiles.is_some(),
        );
        let capacity = record.input.captured_capacity(self.bounds);
        let limits = record.input.captured_limits();
        let first_message = validation::admitted_first_message(&record.input);
        let request = guidance::provisioning_request(
            &record.input.request,
            record.input.managed_agent_instructions.as_deref(),
        );
        let caller = Caller::new(
            SubjectId::new(record.owner),
            Authorization::new(record.input.capabilities),
        );
        let work = async {
            let mut input = ProvisionInput {
                creation_fence: creation_fence.clone(),
                behavior: record.input.behavior,
                first_message,
                request,
                runtime_image: record.input.resolved_image,
                capacity,
                limits,
                sandbox_availability: record.input.sandbox_availability,
                key: record.key,
                lease: lease.clone(),
                existing_sandbox_id: record.sandbox_id,
                existing_agent_id: record.agent_id,
                actor: record.input.actor,
                canary_profiles,
                repository_access_pin: record.repository_access_pin,
            };
            self.preflight_repository(
                &caller,
                &mut input,
                record.repository_commit.as_deref(),
                record.public_repository.as_ref(),
            )
            .await?;
            self.provision(&caller, input).await
        };
        // Confirm the returned claim before the worker begins. Once it is
        // running, renewal and provisioning must both make progress while a
        // child transaction holds the outer claim row.
        let outcome = run_with_lifecycle_renewal(
            HEARTBEAT,
            || self.operations.renew(&lease),
            || layer2_core::StoreError::Unavailable("lifecycle lease renewal timed out".into()),
            work,
        )
        .await?;
        let outcome = match outcome {
            Ok(agent) => WorkerOutcome::Provisioned(agent),
            Err(AgentLifecycleProvisioningError::Unavailable) => WorkerOutcome::Unavailable,
            Err(AgentLifecycleProvisioningError::ConnectionRequired {
                services,
                connection_target,
            }) => WorkerOutcome::Connection((services, connection_target)),
            Err(AgentLifecycleProvisioningError::RepositoryAccessRequired {
                connection_target,
                reason,
                repair,
            }) => WorkerOutcome::Repository((connection_target, reason, repair)),
            Err(error) => WorkerOutcome::Terminal(error),
        };
        match worker_outcome_route(outcome) {
            WorkerOutcomeRoute::Succeed(agent_id) => {
                self.operations.succeed(&lease, &agent_id).await?;
                diagnostics.finished(End::Succeeded);
                Ok(())
            }
            WorkerOutcomeRoute::Retry => self.operations.retry(&lease, attempts).await,
            WorkerOutcomeRoute::WaitForConnection((services, connection_target)) => {
                self.operations
                    .wait_for_connection(&lease, services, connection_target, None)
                    .await
            }
            WorkerOutcomeRoute::WaitForRepository((connection_target, reason, repair)) => {
                self.operations
                    .wait_for_repository_access(
                        &lease,
                        connection_target,
                        reason,
                        repair.map(|detail| *detail),
                    )
                    .await
            }
            WorkerOutcomeRoute::SettleFailure(error) => {
                let detail = match &error {
                    AgentLifecycleProvisioningError::Conflict(detail) => Some(detail.as_str()),
                    _ => None,
                };
                let quota = match &error {
                    AgentLifecycleProvisioningError::SandboxLimitReached {
                        limit,
                        live,
                        quota_usage,
                    } => Some((*limit, *live, *quota_usage)),
                    _ => None,
                };
                let settled = settle_worker_failure(
                    (detail, PREPARATION_FAILED, self.native_prepared.as_ref()),
                    (fresh_sandbox, quota),
                    |store| {
                        let message = error.to_string();
                        let owner = &caller.subject;
                        let lease = &lease;
                        async move { store.retire_failed_bootstrap(owner, lease, &message).await }
                    },
                    || self.operations.retry_sandbox_quota(&lease, quota_refusals),
                    || {
                        self.failure_metadata_enabled
                            .get()
                            .copied()
                            .unwrap_or(false)
                    },
                    |receipt| {
                        let (failure, code) = match receipt {
                            WorkerFailureReceipt::Quota(evidence) => (
                                evidence.map(|(limit, live, quota_usage)| {
                                    AgentLifecycleFailure::SandboxLimitReached {
                                        limit,
                                        live,
                                        quota_usage,
                                    }
                                }),
                                RefusalCode::SandboxLimitReached,
                            ),
                            WorkerFailureReceipt::Ordinary => (None, RefusalCode::CreationFailed),
                        };
                        let message = error.to_string();
                        let owner = &caller.subject;
                        let lease = &lease;
                        let fence = creation_fence.as_ref();
                        async move {
                            self.record_terminal_failure(
                                owner, lease, fence, &message, failure, code,
                            )
                            .await
                        }
                    },
                )
                .await?;
                match settled {
                    WorkerFailureWritten::Terminal => diagnostics.finished(End::Failed),
                    WorkerFailureWritten::Requeued => {}
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
impl InlineAgentLifecycle {
    pub(super) async fn resume_fixture_worker(
        &self,
        owner: &SubjectId,
        pending_id: &str,
    ) -> crate::store::LifecycleRecord {
        let progress = async {
            loop {
                let row = self
                    .operations
                    .read_for_owner(owner, pending_id)
                    .await
                    .unwrap()
                    .unwrap();
                if row.agent_id.is_some() {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            result = self.recheck_connection(pending_id) => panic!("worker exited before binding its Agent: {result:?}"),
            row = tokio::time::timeout(Duration::from_secs(10), progress) => row.unwrap(),
        }
    }
}
