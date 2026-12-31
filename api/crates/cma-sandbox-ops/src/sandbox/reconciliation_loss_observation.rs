//! Reconcile retained-binding loss against current placement and durable custody.

use std::{
    future::Future,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    rfc3339_at,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest, SandboxStoreError},
        Sandbox,
    },
    SandboxId,
};
use layer3_adapter::{
    binding_diagnostics::{measure, Stage},
    SandboxAdapter,
};
use tokio::time::Instant;

use crate::{
    reconciliation_diagnostics, reconciliation_interruption,
    reconciliation_loss_observation::{loss_kind, LossObservation},
};

use super::reconciliation_loss_rules::{
    completed_loss_revision, handled_loss, registered_loss_publisher, retain_lost_binding,
    startup_loss_page, StartupPage,
};

pub const STORE_STEP: Duration = Duration::from_secs(5);

// formal: blocked — Tokio timeout forwards the store result or reports the elapsed step. | reconciliation_loss::loss_fallback_deadline_includes_the_provider_observation
pub async fn bound_store_step<T>(
    budget: Duration,
    name: &'static str,
    operation: impl Future<Output = Result<T, SandboxStoreError>>,
) -> Result<T, SandboxStoreError> {
    tokio::time::timeout(budget, operation)
        .await
        .map_err(|_| SandboxStoreError::Unavailable(format!("{name} deadline exceeded")))?
}

#[async_trait::async_trait]
pub trait LossRecoveryStore: Send + Sync {
    fn check_current_sandbox(&self, id: &SandboxId) -> Result<(), SandboxStoreError>;

    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError>;
}

#[async_trait::async_trait]
pub trait RegisteredLossRecovery: Send + Sync {
    async fn recover_registered_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
        scope: &WorkScope<'_>,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError>;
}

pub struct LossTarget<'a> {
    pub sandbox: &'a Sandbox,
    pub lease: Option<&'a ActiveOpLease>,
    pub observed_at: SystemTime,
}

// formal: blocked — Clock, provider observation and store effects use the proved retain_lost_binding, registered_loss_publisher and handled_loss decisions. | reconciliation_loss::loss_checks_placement_before_writing_the_original_observation
pub async fn recover_missing(
    adapter: &dyn SandboxAdapter,
    store: &dyn LossRecoveryStore,
    publisher: Option<(&dyn RegisteredLossRecovery, bool)>,
    target: LossTarget<'_>,
    scope: &WorkScope<'_>,
) -> Result<bool, SandboxStoreError> {
    let LossTarget {
        sandbox,
        lease,
        observed_at,
    } = target;
    let fallback_deadline = Instant::now() + STORE_STEP;
    let mut result = LossObservation::new(&sandbox.id);
    // Keep the pre-inspection time so later Agent work supersedes the observation.
    let interruption_cause =
        reconciliation_interruption::observe(adapter, sandbox, observed_at).await;
    store.check_current_sandbox(&sandbox.id)?;
    let request = SandboxRuntimeLossRequest {
        sandbox_id: sandbox.id.clone(),
        expected_revision: sandbox.revision,
        expected_lease: lease.cloned(),
        expected_runtime: sandbox.runtime.clone(),
        native_retirement_finality: false,
        retain_runtime: retain_lost_binding(
            sandbox.lifecycle.home.is_some(),
            sandbox
                .runtime
                .as_ref()
                .map(|binding| binding.runtime_id.as_bytes()),
        ),
        interruption_cause,
        observed_at: rfc3339_at(observed_at),
    };
    let outcome = measure(
        Stage::Transaction,
        async {
            if let Some(publisher) = registered_loss_publisher(publisher) {
                publisher
                    .recover_registered_runtime_loss(request, scope)
                    .await
            } else {
                bound_store_step(
                    fallback_deadline.saturating_duration_since(Instant::now()),
                    "startup replaced runtime recovery",
                    store.recover_runtime_loss(request),
                )
                .await
            }
        },
        reconciliation_diagnostics::loss_outcome,
    )
    .await;
    result.finish(&outcome);
    Ok(handled_loss(loss_kind(outcome?)))
}

#[async_trait::async_trait]
pub trait BindingPagePort: Send + Sync {
    async fn advance_startup_recovery(
        &self,
    ) -> Result<StartupPage<ScopedCursor<String>>, SandboxStoreError>;

    async fn recover_binding_page(
        &self,
        cursor: Option<&ScopedCursor<String>>,
    ) -> Result<StartupPage<ScopedCursor<String>>, SandboxStoreError>;
}

// formal: blocked — Lock and awaited page effects use startup_loss_page and completed_loss_revision. | reconciliation_loss::startup_page_preserves_cursor_and_records_only_final_settlement
pub async fn scoped_binding_page(
    port: &dyn BindingPagePort,
    startup_revision: &Mutex<Option<u64>>,
    placement_revision: u64,
    registered_membership: bool,
    cursor: Option<&ScopedCursor<String>>,
) -> Result<StartupPage<ScopedCursor<String>>, SandboxStoreError> {
    let started = *startup_revision
        .lock()
        .expect("reconciliation startup revision");
    if startup_loss_page(registered_membership, started, placement_revision) {
        let page = port.advance_startup_recovery().await?;
        if let Some(revision) = completed_loss_revision(placement_revision, &page) {
            *startup_revision
                .lock()
                .expect("reconciliation startup revision") = Some(revision);
        }
        Ok(page)
    } else {
        port.recover_binding_page(cursor).await
    }
}
