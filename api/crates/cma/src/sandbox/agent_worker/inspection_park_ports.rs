//! Bind inspection parking to CMA's retained Store observation and failure classifier.
use super::super::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin};
use super::support::WorkerFailure;
use super::*;
use crate::store::agent_failure_pacing::ConnectionRetryObservation;
use cma_sandbox_ops::agent_worker::inspection_park::{self as rules, Inspection};
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Sandbox};
use layer3_adapter::owner_protocol::InspectionRefusal;

pub(super) use cma_sandbox_ops::agent_worker::inspection_park::{observe, ATTEMPT};

impl AgentWorker {
    // formal: blocked — Bind the original Store to its Ops inspection confirmation. | AgentLifecycleStore | confirm_inspection | inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
    pub(super) async fn confirm_inspection(
        &self,
        agent: &Agent,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
    ) -> Result<(), WorkerFailure> {
        rules::confirm_inspection(self.dependencies.store.as_ref(), agent, sandbox, lease).await
    }

    // formal: blocked — Retain the caller's execute-origin error and original Store. | AgentLifecycleStore and LifecycleAttempt | park_numbered_inspection | inspection_park::numbered_park_requires_exact_owner_runtime_and_failure
    pub(super) async fn park_failed_inspection(
        &self,
        attempt: &LifecycleAttempt,
        token: &OwnershipToken,
        observed: &OnceLock<Inspection>,
    ) -> Result<bool, LifecycleTaskFailure> {
        rules::park_numbered_inspection(self.dependencies.store.as_ref(), token, observed)
            .await
            .map_err(|error| attempt.store(Origin::Execute, error))
    }
}

/// One retained recovery's admitted observation and its receiver's refusal. The
/// outermost run of the authority owns the slot because a refusal cancels the run.
#[derive(Default)]
pub(super) struct RetainedAttempt {
    admitted: OnceLock<ConnectionRetryObservation>,
    refusal: Arc<OnceLock<InspectionRefusal>>,
}

tokio::task_local! {
    pub(super) static RETAINED: Arc<RetainedAttempt>;
}

impl RetainedAttempt {
    pub(super) fn admit(
        &self,
        observed: ConnectionRetryObservation,
    ) -> &ConnectionRetryObservation {
        self.admitted.get_or_init(move || observed)
    }

    pub(super) fn admitted(&self) -> Option<&ConnectionRetryObservation> {
        self.admitted.get()
    }

    pub(super) fn observer(&self) -> impl Fn(InspectionRefusal) + Send + Sync + 'static {
        let refusal = self.refusal.clone();
        move |observed| {
            let _ = refusal.set(observed);
        }
    }
}

impl AgentWorker {
    /// Park a retained recovery whose bound receiver refused this exact owner.
    pub(super) async fn park_retained_refusal(
        &self,
        store: &crate::store::MongoSandboxStore,
        token: &OwnershipToken,
        attempt: &RetainedAttempt,
    ) -> Result<bool, layer2_core::sandbox::store::SandboxStoreError> {
        let (Some(retry), Some(refusal)) = (attempt.admitted.get(), attempt.refusal.get()) else {
            return Ok(false);
        };
        if !rules::matches_retained_inspection(refusal, token, retry.inspected_runtime()) {
            return Ok(false);
        }
        store
            .park_retained_inspection(retry, token, refusal.failure)
            .await
    }
}
