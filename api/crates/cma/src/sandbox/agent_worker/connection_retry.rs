//! Recover an authenticated retained connection under the routed Agent owner.
use std::future::Future;
use std::sync::Arc;
use std::time::SystemTime;

use layer2_core::agent_ownership::{
    execution_authority, AgentPlacementTarget, Authority, ScopedCandidate, WorkScope,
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

pub(super) enum RetainedRun<T> {
    Completed(T),
    Parked,
}

// formal: no decision — Tokio's AccessError means this task has no scoped attempt; build the outermost one in that case.
fn retained_attempt() -> (Arc<RetainedAttempt>, bool) {
    match RETAINED.try_with(Clone::clone) {
        Ok(attempt) => (attempt, true),
        Err(_) => (Arc::new(RetainedAttempt::default()), false),
    }
}

#[cfg(test)]
#[test]
fn retained_attempt_scope_reuses_only_the_task_local_attempt() {
    let (first, routed) = retained_attempt();
    assert!(!routed);
    let (other, _) = retained_attempt();
    assert!(!Arc::ptr_eq(&first, &other));
    RETAINED.sync_scope(first.clone(), || {
        let (attempt, routed) = retained_attempt();
        assert!(routed);
        assert!(Arc::ptr_eq(&first, &attempt));
    });
}

impl AgentWorker {
    // formal: blocked — Scope the retained runtime IO and pass the actual hold to sandbox::live_agents::recovery::wake_rule::connection_retry_wake. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(super) async fn reconcile_retained_connection(
        &self,
        store: &MongoSandboxStore,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentConnectionRecoveryCandidate>,
    ) -> Result<bool, SandboxStoreError> {
        let observed = &candidate.id;
        if !scope.accepts(candidate)
            || observed.sandbox_id != candidate.sandbox_id
            || !observed.recovery_eligible
            || self
                .dependencies
                .store
                .agent_inspection_parked(&observed.agent_id)
                .await?
        {
            return Ok(false);
        }
        let placement = AgentPlacementTarget {
            agent_id: observed.agent_id.clone(),
            sandbox_id: candidate.sandbox_id.clone(),
        };
        // The routed sweep has already acquired the exact placement. Never
        // substitute a fresh epoch for a stale or differently scoped execution.
        let authority = match execution_authority() {
            Some(authority) => authority,
            None => {
                let coordinator = self
                    .config
                    .ownership
                    .as_ref()
                    .ok_or(SandboxStoreError::Conflict)?;
                let Some(authority) = coordinator
                    .acquire_target(&placement)
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                else {
                    return Ok(false);
                };
                authority
            }
        };
        if authority.placement_target() != Some(&placement)
            || authority.token.agent_id != observed.agent_id
            || authority.token.instance_id != scope.member_instance_id
            || authority.token.protocol != scope.protocol
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent recovery receiver has different placement",
            ));
        }
        if !authority.is_current() {
            return Ok(false);
        }
        let target = LiveAgentTarget {
            agent_id: observed.agent_id.clone(),
            conversation_id: observed.conversation_id.clone(),
            runtime_generation: observed.runtime_generation,
        };
        // A routed sweep owns the outermost run of this authority and parks after it.
        let (attempt, routed) = retained_attempt();
        let work = async {
            let attempt_started = tokio::time::Instant::now();
            let now = SystemTime::now();
            let retry = match store.admit_connection_retry(observed, now).await? {
                ConnectionRetryAdmission::Due(retry) => retry,
                ConnectionRetryAdmission::PacedUntil(until) => {
                    self.schedule_message_connection_wake(store, &target.agent_id, now, until)
                        .await;
                    return Ok(false);
                }
                ConnectionRetryAdmission::Superseded | ConnectionRetryAdmission::Held => {
                    return Ok(false)
                }
            };
            if self.config.parent_not_ready_pacing_enabled && !retry.parents_ready {
                if authority.is_current() {
                    self.record_retained_refusal(
                        store,
                        &target.agent_id,
                        &retry,
                        ConnectionRetryRefusal::ParentNotReady,
                        now + attempt_started.elapsed(),
                    )
                    .await?;
                }
                return Ok(false);
            }
            let ConnectionRetryAdmission::Due(retry) =
                store.claim_retained_inspection(retry).await?
            else {
                return Ok(false);
            };
            let retry = attempt.admit(retry);
            let attached = layer3_adapter::owner_protocol::observe_inspection_failure(
                attempt.observer(),
                None,
                Box::pin(self.attach_runtime_witness(
                    store,
                    &authority,
                    &target,
                    &candidate.sandbox_id,
                    None,
                )),
            )
            .await;
            match attached {
                Ok(installed) => {
                    // A consumed park is confirmed before recovery reports success. Until
                    // then the verified attachment keeps this attempt's exact witness, and
                    // the next sweep completes the retirement without a receiver exchange.
                    let retired = !retry.consumed_park()
                        || (authority.is_current()
                            && store
                                .complete_retained_inspection(retry)
                                .await
                                .unwrap_or_else(|error| {
                                    tracing::warn!(agent_id = %target.agent_id, %error, "Confirming a consumed Agent inspection park failed");
                                    false
                                }));
                    if !retired {
                        self.hold_retained_retirement(&target.agent_id, attempt.clone())?;
                        return Err(SandboxStoreError::Unavailable(
                            "consumed Agent inspection park was not retired".into(),
                        ));
                    }
                    self.clear_on_demand_attachment(&target.agent_id);
                    if installed {
                        self.wake_command_scheduler(&target.agent_id);
                    }
                    if authority.is_current() {
                        if let Err(error) = store.clear_connection_retry(retry).await {
                            tracing::debug!(agent_id = %target.agent_id, %error, "Clearing retained connection retry evidence failed");
                        }
                    }
                    Ok(installed)
                }
                Err(AttachmentFailure::PacedUntil { observed_at, until }) => {
                    self.schedule_message_connection_wake(
                        store,
                        &target.agent_id,
                        observed_at,
                        until,
                    )
                    .await;
                    Ok(false)
                }
                Err(AttachmentFailure::Store(SandboxStoreError::Conflict)) => Ok(false),
                Err(AttachmentFailure::RetryAttachment(_)) if authority.is_current() => {
                    self.record_retained_refusal(
                        store,
                        &target.agent_id,
                        retry,
                        ConnectionRetryRefusal::RuntimeUnavailable,
                        now + attempt_started.elapsed(),
                    )
                    .await?;
                    Ok(false)
                }
                Err(error) => Err(error.into()),
            }
        };
        if routed {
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
    pub(super) async fn run_parking_retained<T>(
        &self,
        store: &MongoSandboxStore,
        authority: &Arc<Authority>,
        attempt: Arc<RetainedAttempt>,
        work: impl Future<Output = Result<T, SandboxStoreError>>,
    ) -> Result<RetainedRun<T>, SandboxStoreError> {
        match authority.run(RETAINED.scope(attempt.clone(), work)).await {
            Ok(result) => result.map(RetainedRun::Completed),
            Err(_) => {
                if authority.receiver_cancelled()
                    && self
                        .park_retained_refusal(store, &authority.token, &attempt)
                        .await?
                {
                    return Ok(RetainedRun::Parked);
                }
                Err(SandboxStoreError::Conflict)
            }
        }
    }

    /// A parked Agent waits for its operator or probe. The one exception is a park this
    /// process consumed and verified: its conversation stays attached here, and the sweep
    /// completes the retirement under the same owner.
    pub(super) async fn parked_for_reconciliation(
        &self,
        store: &MongoSandboxStore,
        target: &LiveAgentTarget,
    ) -> Result<bool, SandboxStoreError> {
        use layer2_core::sandbox::store::AgentWorkerStore as _;
        if !store.agent_inspection_parked(&target.agent_id).await? {
            return Ok(false);
        }
        Ok(!(self.dependencies.registry.target_is_attached(target)
            && self.retained_retirement(&target.agent_id)?.is_some()))
    }

    fn retained_retirements(&self) -> Result<RetainedRetirementsGuard<'_>, SandboxStoreError> {
        self.retained_retirements.lock().map_err(|_| {
            SandboxStoreError::Unavailable("retained retirement state was poisoned".into())
        })
    }

    fn hold_retained_retirement(
        &self,
        agent: &AgentId,
        attempt: Arc<RetainedAttempt>,
    ) -> Result<(), SandboxStoreError> {
        let mut held = self.retained_retirements()?;
        held.insert(agent.clone(), attempt);
        Ok(())
    }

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
        match store.complete_retained_inspection(observed).await {
            Ok(true) => {
                let mut held = self.retained_retirements()?;
                if held
                    .get(&target.agent_id)
                    .is_some_and(|current| Arc::ptr_eq(current, &attempt))
                {
                    held.remove(&target.agent_id);
                }
                drop(held);
                // Commands deferred behind the unconfirmed park may now run.
                self.wake_command_scheduler(&target.agent_id);
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(agent_id = %target.agent_id, %error, "Completing a consumed Agent inspection park retirement failed");
            }
        }
        Ok(())
    }

    // formal: blocked — The MongoDB writer supplies the committed deadline to schedule_message_connection_wake, which calls sandbox::live_agents::recovery::wake_rule::connection_retry_wake. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    async fn record_retained_refusal(
        &self,
        store: &MongoSandboxStore,
        agent_id: &AgentId,
        observation: &ConnectionRetryObservation,
        refusal: ConnectionRetryRefusal,
        completed_at: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let committed = store
            .record_connection_retry_deadline(
                observation,
                refusal,
                completed_at,
                self.config.retry_delay,
            )
            .await?;
        if let Some(until) = committed
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339)
        {
            self.schedule_message_connection_wake(store, agent_id, completed_at, until)
                .await;
        }
        Ok(())
    }

    // formal: blocked — The configured Agent scheduler and MongoDB ledger feed sandbox::live_agents::recovery::wake_rule::connection_retry_wake. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    async fn schedule_message_connection_wake(
        &self,
        store: &MongoSandboxStore,
        agent_id: &AgentId,
        observed_at: SystemTime,
        until: u64,
    ) {
        if let Some(demand) = &self.config.lazy_idle_attachments {
            demand
                .schedule_retained_retry(store, agent_id, observed_at, until)
                .await;
        }
    }
}
