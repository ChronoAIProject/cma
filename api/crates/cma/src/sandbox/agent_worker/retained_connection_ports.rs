//! Recover an authenticated retained connection under the routed Agent owner.
use std::future::Future;
use std::sync::Arc;
use std::time::SystemTime;

use cma_sandbox_ops::agent_worker::retained_retirement::{finish_attached_retirement, parked_for_reconciliation};
use cma_sandbox_ops::agent_worker::{
    retained_parent_rules::RetainedRetryRead,
    retained_settlement::{settle_retained_attachment, RetainedSettlementPort},
    retained_receiver_admission::qualify_retained_receiver,
    retained_retry_admission::RetainedRetryAdmissionPort,
    retained_retry_attempt::{run_retained_retry_attempt, RetainedRetryAttemptPort},
    retained_retry_outcome_rules::RetainedRetryFailure,
};
use layer2_core::agent_ownership::{
    Authority, ScopedCandidate, WorkScope,
};
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError};
use layer2_core::AgentId;

use super::inspection_park::{RetainedAttempt, RETAINED};
use super::startup_support::AttachmentFailure;
use super::AgentWorker;
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::store::agent_failure_pacing::{
    ConnectionRetryAdmission, ConnectionRetryObservation, ConnectionRetryRefusal,
};
use crate::store::MongoSandboxStore;

type RetainedRetirementsGuard<'a> =
    std::sync::MutexGuard<'a, std::collections::HashMap<AgentId, Arc<RetainedAttempt>>>;

pub(super) use cma_sandbox_ops::agent_worker::retained_execution::RetainedRun;

impl AgentWorker {
    // formal: blocked — Forward the original retained receiver and private attempt through the routed authority. | Tokio task locals, Store and ownership | retained_connection::retained_retry_attempt_keeps_the_claimed_observation
    pub(super) async fn reconcile_retained_connection(
        &self,
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentConnectionRecoveryCandidate>,
    ) -> Result<bool, SandboxStoreError> {
        let observed = &candidate.id;
        let Some(authority) = qualify_retained_receiver(
            scope,
            candidate,
            self.config.ownership.as_deref(),
            async {
                self.dependencies
                    .store
                    .agent_inspection_parked(&observed.agent_id)
                    .await
            },
        )
        .await?
        else {
            return Ok(false);
        };
        let target = LiveAgentTarget {
            agent_id: observed.agent_id.clone(),
            conversation_id: observed.conversation_id.clone(),
            runtime_generation: observed.runtime_generation,
        };
        // A routed sweep owns the outermost run of this authority and parks after it.
        let routed = RETAINED.try_with(Clone::clone).ok();
        let attempt = routed.clone().unwrap_or_default();
        let effects = RetainedRetryAdmission {
            worker: self,
            authority: &authority,
            store,
            candidate: observed,
            attempt: &attempt,
            target: &target,
            sandbox: &candidate.sandbox_id,
        };
        let work = run_retained_retry_attempt(
            &effects,
            self.config.parent_not_ready_pacing_enabled,
        );
        if routed.is_some() {
            return authority
                .run(Box::pin(work))
                .await
                .map_err(|_| SandboxStoreError::Conflict)?;
        }
        match self
            .run_parking_retained(store, &authority, attempt.clone(), Box::pin(work))
            .await?
        {
            RetainedRun::Completed(installed) => Ok(installed),
            RetainedRun::Parked => Ok(false),
        }
    }

    /// Run connection work as the outermost user of this authority. A receiver refusal
    /// revokes the authority and cancels the work, so a refused retained recovery is
    /// parked only after the run, under the epoch that admitted it.
    // formal: blocked — Forward the original task-local attempt and defer the fenced Store park until receiver cancellation. | Tokio task local and MongoDB | retained_connection::retained_execution_parks_only_the_cancelled_receiver
    pub(super) async fn run_parking_retained<T>(
        &self,
        store: &MongoSandboxStore,
        authority: &Arc<Authority>,
        attempt: Arc<RetainedAttempt>,
        work: impl Future<Output = Result<T, SandboxStoreError>>,
    ) -> Result<RetainedRun<T>, SandboxStoreError> {
        cma_sandbox_ops::agent_worker::retained_execution::run_parking_retained(
            authority,
            RETAINED.scope(attempt.clone(), work),
            async {
                self.park_retained_refusal(store, &authority.token, &attempt)
                    .await
            },
        )
        .await
    }

    /// A parked Agent waits for its operator or probe. The one exception is a park this
    /// process consumed and verified: its conversation stays attached here, and the sweep
    /// completes the retirement under the same owner.
    // formal: blocked — Forward the retained park, live registry and mutex observations. | MongoDB, registry or retirement mutex | retained_connection::held_retirement_keeps_park_and_command_order
    pub(super) async fn parked_for_reconciliation(
        &self,
        store: &MongoSandboxStore,
        target: &LiveAgentTarget,
    ) -> Result<bool, SandboxStoreError> {
        use layer2_core::sandbox::store::AgentWorkerStore as _;
        parked_for_reconciliation(
            store.agent_inspection_parked(&target.agent_id),
            || self.dependencies.registry.target_is_attached(target),
            || Ok(self.retained_retirement(&target.agent_id)?.is_some()),
        )
        .await
    }

    // formal: blocked — Acquire the retirement map or report the original poisoned-lock diagnostic. | MongoDB, registry or retirement mutex | retained_connection::held_retirement_keeps_park_and_command_order
    fn retained_retirements(&self) -> Result<RetainedRetirementsGuard<'_>, SandboxStoreError> {
        self.retained_retirements.lock().map_err(|_| {
            SandboxStoreError::Unavailable("retained retirement state was poisoned".into())
        })
    }

    // formal: blocked — Store the original attempt in the retirement map. | MongoDB, registry or retirement mutex | retained_connection::held_retirement_keeps_park_and_command_order
    fn hold_retained_retirement(
        &self,
        agent: &AgentId,
        attempt: Arc<RetainedAttempt>,
    ) -> Result<(), SandboxStoreError> {
        let mut held = self.retained_retirements()?;
        held.insert(agent.clone(), attempt);
        Ok(())
    }

    // formal: blocked — Read the same Agent's held attempt from the retirement map. | MongoDB, registry or retirement mutex | retained_connection::held_retirement_keeps_park_and_command_order
    fn retained_retirement(
        &self,
        agent: &AgentId,
    ) -> Result<Option<Arc<RetainedAttempt>>, SandboxStoreError> {
        let held = self.retained_retirements()?;
        Ok(held.get(agent).cloned())
    }

    #[cfg(test)]
    pub(crate) fn poison_retained_retirements_for_test(&self, target: &LiveAgentTarget) {
        assert!(self.dependencies.registry.target_is_attached(target));
        let held = self.retained_retirements.lock().unwrap();
        assert!(held
            .get(&target.agent_id)
            .and_then(|attempt| attempt.admitted())
            .is_some_and(ConnectionRetryObservation::consumed_park));
        let interruption = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _held = held;
            panic!("interrupted retained retirement update");
        }));
        assert!(interruption.is_err());
        assert!(self.retained_retirements.is_poisoned());
    }

    /// Finish retiring a park this owner consumed for a conversation it holds attached.
    // formal: blocked — Complete only the original admitted attempt and release its exact Arc before waking. | MongoDB, registry or retirement mutex | retained_connection::held_retirement_keeps_park_and_command_order
    pub(super) async fn complete_attached_retirement(
        &self,
        store: &MongoSandboxStore,
        target: &LiveAgentTarget,
    ) -> Result<(), SandboxStoreError> {
        let Some(attempt) = self.retained_retirement(&target.agent_id)? else {
            return Ok(());
        };
        let Some(observed) = attempt.admitted() else {
            return Ok(());
        };
        finish_attached_retirement(
            &target.agent_id,
            store.complete_retained_inspection(observed),
            || {
                let mut held = self.retained_retirements()?;
                if held
                    .get(&target.agent_id)
                    .is_some_and(|current| Arc::ptr_eq(current, &attempt))
                {
                    held.remove(&target.agent_id);
                }
                Ok(())
            },
            || self.wake_command_scheduler(&target.agent_id),
        )
        .await
    }

    // formal: blocked — Write the original retry observation through the fenced Store. | MongoDB | retained_connection::retained_retry_attempt_keeps_the_claimed_observation
    async fn record_retained_refusal(
        &self,
        store: &MongoSandboxStore,
        observation: &ConnectionRetryObservation,
        refusal: ConnectionRetryRefusal,
        completed_at: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        store
            .record_connection_retry(observation, refusal, completed_at, self.config.retry_delay)
            .await
            .map(|_| ())
    }
}

struct RetainedRetryAdmission<'a> {
    worker: &'a AgentWorker,
    authority: &'a Authority,
    store: &'a MongoSandboxStore,
    candidate: &'a AgentConnectionRecoveryCandidate,
    attempt: &'a Arc<RetainedAttempt>,
    target: &'a LiveAgentTarget,
    sandbox: &'a layer2_core::SandboxId,
}

// formal: blocked — Carry each Mongo retry observation through its corresponding typed port variant. | private MongoDB evidence | retained_connection::retained_retry_keeps_parent_refusal_before_the_claim
fn retained_retry_read(read: ConnectionRetryAdmission) -> RetainedRetryRead<ConnectionRetryObservation> {
    match read {
        ConnectionRetryAdmission::Superseded => RetainedRetryRead::Superseded,
        ConnectionRetryAdmission::Held => RetainedRetryRead::Held,
        ConnectionRetryAdmission::Due(retry) => RetainedRetryRead::Due(retry),
    }
}

impl RetainedRetryAdmissionPort for RetainedRetryAdmission<'_> {
    type Retry = ConnectionRetryObservation;

    // formal: blocked — Read the exact original candidate through MongoDB. | MongoDB | retained_connection::retained_retry_keeps_parent_refusal_before_the_claim
    async fn admit(&self, now: SystemTime) -> Result<RetainedRetryRead<Self::Retry>, SandboxStoreError> {
        self.store.admit_connection_retry(self.candidate, now).await.map(retained_retry_read)
    }

    // formal: no decision — Copy the original retry's parent readiness observation.
    fn parents_ready(&self, retry: &Self::Retry) -> bool {
        retry.parents_ready
    }

    // formal: blocked — Sample the authority's live clock only on parent deferral. | ownership clock | retained_connection::retained_retry_keeps_parent_refusal_before_the_claim
    fn owner_is_current(&self) -> bool {
        self.authority.is_current()
    }

    // formal: blocked — Record the original observation with the supplied completion time. | MongoDB | retained_connection::retained_retry_keeps_parent_refusal_before_the_claim
    async fn record_parent_refusal(&self, retry: &Self::Retry, at: SystemTime) -> Result<(), SandboxStoreError> {
        self.worker.record_retained_refusal(self.store, retry, ConnectionRetryRefusal::ParentNotReady, at).await
    }

    // formal: blocked — Carry the original admitted value into the fenced inspection claim. | MongoDB | retained_connection::retained_retry_keeps_parent_refusal_before_the_claim
    async fn claim(&self, retry: Self::Retry) -> Result<RetainedRetryRead<Self::Retry>, SandboxStoreError> {
        self.store.claim_retained_inspection(retry).await.map(retained_retry_read)
    }
}

struct RetainedSettlement<'a> {
    worker: &'a AgentWorker,
    authority: &'a Authority,
    store: &'a MongoSandboxStore,
    attempt: &'a Arc<RetainedAttempt>,
}

impl RetainedSettlementPort for RetainedSettlement<'_> {
    type Retry = ConnectionRetryObservation;

    // formal: blocked — Sample live ownership through the original clock. | Authority | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
    fn owner_is_current(&self) -> bool {
        self.authority.is_current()
    }

    // formal: blocked — Read consumption from the exact stored inspection observation. | private Store evidence | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
    fn consumed_park(&self, retry: &Self::Retry) -> bool {
        retry.consumed_park()
    }

    // formal: blocked — Confirm the original inspected runtime through the Store. | MongoDB | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
    async fn complete_inspection(&self, retry: &Self::Retry) -> Result<bool, SandboxStoreError> {
        self.store.complete_retained_inspection(retry).await
    }

    // formal: blocked — Keep the original attempt for its later fenced retirement. | mutex | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
    fn hold_retirement(&self, agent: &AgentId) -> Result<(), SandboxStoreError> {
        self.worker.hold_retained_retirement(agent, self.attempt.clone())
    }

    // formal: blocked — Clear the original Agent's request in the registry. | live registry | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
    fn clear_attachment_request(&self, agent: &AgentId) {
        self.worker.clear_on_demand_attachment(agent);
    }

    // formal: blocked — Wake the original Agent on the command scheduler. | scheduler channel | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
    fn wake_agent(&self, agent: &AgentId) {
        self.worker.wake_command_scheduler(agent);
    }

    // formal: blocked — Clear retry evidence for the original Store observation. | MongoDB | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
    async fn clear_retry(&self, retry: &Self::Retry) -> Result<(), SandboxStoreError> {
        self.store.clear_connection_retry(retry).await.map(|_| ())
    }
}
impl RetainedRetryAttemptPort for RetainedRetryAdmission<'_> {
    type AttachmentError = AttachmentFailure;

    // formal: blocked — Keep the same attempt, registry identity and provider reconnect under the original task-local inspection observer. | provider future and task-local observer | retained_connection::retained_retry_attempt_keeps_the_claimed_observation
    async fn attach<'a>(
        &'a self,
        retry: Self::Retry,
    ) -> (&'a Self::Retry, Result<bool, Self::AttachmentError>) {
        let retry = self.attempt.admit(retry);
        let result = layer3_adapter::owner_protocol::observe_inspection_failure(
            self.attempt.observer(),
            None,
            Box::pin(self.worker.attach_runtime_witness(
                self.store,
                self.authority,
                self.target,
                self.sandbox,
                None,
            )),
        )
        .await;
        (retry, result)
    }

    // formal: blocked — Settle the same admitted witness using the original Registry, Store and command wake. | MongoDB and registry | retained_connection::retained_attachment_settlement_confirms_park_before_reporting
    async fn settle(
        &self,
        retry: &Self::Retry,
        installed: bool,
    ) -> Result<bool, SandboxStoreError> {
        settle_retained_attachment(
            &RetainedSettlement {
                worker: self.worker,
                authority: self.authority,
                store: self.store,
                attempt: self.attempt,
            },
            retry,
            &self.target.agent_id,
            installed,
        )
        .await
    }

    // formal: blocked — Project the actual Store or reconnect failure and sample ownership only for the original retry variant. | legacy Store errors and live clock | retained_connection::retained_retry_attempt_keeps_the_claimed_observation
    fn observe_failure(
        &self,
        error: Self::AttachmentError,
    ) -> RetainedRetryFailure<Self::AttachmentError> {
        match error {
            AttachmentFailure::Store(SandboxStoreError::Conflict) => {
                RetainedRetryFailure::StoreConflict
            }
            error @ AttachmentFailure::RetryAttachment(_) => {
                RetainedRetryFailure::AttachmentRetry {
                    current: self.authority.is_current(),
                    error,
                }
            }
            error @ AttachmentFailure::Store(_) => RetainedRetryFailure::Other(error),
        }
    }

    // formal: blocked — Write the original runtime refusal and completion time through the fenced Store. | MongoDB | retained_connection::retained_retry_attempt_keeps_the_claimed_observation
    async fn record_runtime_refusal(
        &self,
        retry: &Self::Retry,
        at: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.worker
            .record_retained_refusal(
                self.store,
                retry,
                ConnectionRetryRefusal::RuntimeUnavailable,
                at,
            )
            .await
    }
}
