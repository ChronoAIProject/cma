//! One identity-bearing outcome even when the binding deadline drops recovery.
use super::*;

pub(super) struct LossObservation<'a> {
    sandbox: &'a SandboxId,
    started: std::time::Instant,
    outcome: &'static str,
}
impl<'a> LossObservation<'a> {
    pub(super) fn new(sandbox: &'a SandboxId) -> Self {
        Self {
            sandbox,
            started: std::time::Instant::now(),
            outcome: "cancelled",
        }
    }
    pub(super) fn finish(&mut self, result: &Result<SandboxRuntimeLossOutcome, SandboxStoreError>) {
        self.outcome = match result {
            Ok(SandboxRuntimeLossOutcome::RecoveryScheduled) => "recovery_scheduled",
            Ok(SandboxRuntimeLossOutcome::Failed) => "failed",
            Ok(SandboxRuntimeLossOutcome::Superseded) => "superseded",
            Ok(SandboxRuntimeLossOutcome::NotEligible) => "not_eligible",
            Err(_) => "error",
        };
    }
}
impl Drop for LossObservation<'_> {
    fn drop(&mut self) {
        tracing::info!(sandbox_id = %self.sandbox, outcome = self.outcome,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "runtime loss reconciliation outcome");
    }
}

impl SandboxReconciler {
    pub(in crate::sandbox::reconciliation) async fn recover_missing(
        &self,
        observation: binding_holds::observation::BindingObservation<'_>,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        let sandbox = observation.sandbox;
        let observed_at = observation.observed_at;
        let fallback_deadline = tokio::time::Instant::now() + startup::STORE_STEP;
        let mut result = LossObservation::new(&sandbox.id);
        // Keep the pre-inspection time so later Agent work supersedes the observation.
        let interruption_cause =
            interruption::observe(self.adapter.as_ref(), sandbox, observed_at).await;
        self.check_current_sandbox(&sandbox.id)?;
        let request = SandboxRuntimeLossRequest {
            sandbox_id: sandbox.id.clone(),
            expected_revision: sandbox.revision,
            expected_lease: observation.lease.cloned(),
            expected_runtime: sandbox.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: sandbox.lifecycle.home.is_some()
                && sandbox
                    .runtime
                    .as_ref()
                    .is_some_and(|binding| binding.runtime_id.starts_with("agent-sandbox:")),
            interruption_cause,
            observed_at: rfc3339_at(observed_at),
        };
        let outcome = measure(
            Stage::Transaction,
            async {
                if let Some(publisher) = self
                    .binding_publisher
                    .as_ref()
                    .filter(|publisher| publisher.registered_membership)
                {
                    publisher
                        .store
                        .recover_registered_runtime_loss(request, scope)
                        .await
                } else {
                    startup::bound_store_step(
                        fallback_deadline.saturating_duration_since(tokio::time::Instant::now()),
                        "startup replaced runtime recovery",
                        self.store.recover_runtime_loss(request),
                    )
                    .await
                }
            },
            diagnostics::loss_outcome,
        )
        .await;
        result.finish(&outcome);
        let outcome = outcome?;
        Ok(matches!(
            outcome,
            SandboxRuntimeLossOutcome::RecoveryScheduled | SandboxRuntimeLossOutcome::Failed
        ))
    }
}

pub(super) struct BindingPublisher {
    pub(super) store: Arc<crate::store::MongoSandboxStore>,
    registered_membership: bool,
}

impl BindingPublisher {
    pub(super) fn new(
        store: Arc<crate::store::MongoSandboxStore>,
        registered_membership: bool,
    ) -> Self {
        Self {
            store,
            registered_membership,
        }
    }
}

impl SandboxReconciler {
    pub(super) async fn scoped_binding_page(
        &self,
        view: &ShardView,
        cursor: Option<&layer2_core::agent_ownership::ScopedCursor<String>>,
        shutdown: &tokio::sync::watch::Receiver<bool>,
    ) -> Result<super::startup::StartupPage, SandboxStoreError> {
        use super::{binding_holds::observation::MongoBindingPublisher, startup::StartupPage};

        let scope = view.work_scope().ok_or(SandboxStoreError::Conflict)?;
        let source = self
            .binding_publisher
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let routing = self.routing.as_ref().ok_or(SandboxStoreError::Conflict)?;
        let (client, sandboxes, members) = source.store.reconciliation_collections();
        let publisher = MongoBindingPublisher {
            client,
            sandboxes,
            members: source.registered_membership.then_some(&members),
            ownership: source.store.agent_ownership.as_deref(),
            routing,
            shutdown,
            sandbox_admitted: &source.store.sandbox_admitted,
        };
        let started = *self
            .startup_revision
            .lock()
            .expect("reconciliation startup revision");
        if source.registered_membership && started != Some(scope.placement_revision) {
            let page = self
                .advance_startup_recovery(routing, &publisher, &members, shutdown)
                .await?;
            if matches!(&page, StartupPage::Settled { next: None }) {
                *self
                    .startup_revision
                    .lock()
                    .expect("reconciliation startup revision") = Some(scope.placement_revision);
            }
            Ok(page)
        } else {
            self.recover_binding_page(routing, &scope, cursor, &publisher, shutdown)
                .await
        }
    }
}

#[cfg(test)]
#[path = "reconciliation_fixture.rs"]
mod retained_fixture_entry;
