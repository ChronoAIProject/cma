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
        store::{
            Page, PageRequest, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
            SandboxStoreError,
        },
        RuntimeBinding, Sandbox,
    },
    sandbox_shard_id, SandboxId,
};
use layer3_adapter::{
    binding_diagnostics::{measure, Stage},
    SandboxAdapter,
};
use tokio::time::Instant;

use crate::{
    reconciliation_binding_holds::BindingHolds,
    reconciliation_diagnostics, reconciliation_interruption,
    reconciliation_loss_observation::{loss_kind, LossObservation},
    reconciliation_startup_batch::run as run_startup_batch,
    reconciliation_startup_targets::binding_concurrency,
    rules::RuntimeBindingEvidence,
    runtime_authority_fields::sandbox_home_fields,
    runtime_authority_rules::{startup_binding_authority_matches, StartupBindingAuthority},
};

use super::reconciliation_checkpoint::{startup_page_end, startup_page_row};
use super::reconciliation_loss_rules::{
    completed_loss_revision, handled_loss, registered_loss_publisher, retain_lost_binding,
    startup_loss_page, startup_page_progress, StartupPage, StartupPageProgress,
};

pub const STORE_STEP: Duration = Duration::from_secs(5);
pub const PAGE_ADMISSION: Duration = Duration::from_secs(8);
const PAGE_DISCOVERY: Duration = Duration::from_secs(12);

#[async_trait::async_trait]
pub trait StartupBindingAttempt: Send + Sync {
    fn current(&self) -> bool;

    async fn recover(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError>;
}

// formal: blocked — Run discovery, admission clock and scoped attempt effects. The row, final cursor, headroom and drained progress use their proved rules. | reconciliation_loss::startup_page_validates_before_headroom_and_recovery
pub async fn settle_startup_page(
    adapter: &dyn SandboxAdapter,
    holds: &BindingHolds,
    scope: &WorkScope<'_>,
    request: &PageRequest,
    discover: impl Future<Output = Result<Page<Sandbox>, SandboxStoreError>>,
    attempt: &dyn StartupBindingAttempt,
) -> Result<StartupPage<ScopedCursor<String>>, SandboxStoreError> {
    let page = bound_store_step(PAGE_DISCOVERY, "startup binding discovery", discover).await?;
    if !attempt.current() {
        return Ok(StartupPage::AuthorityLost);
    }
    validate_startup_page(scope, request, &page)?;
    let limit = binding_concurrency(adapter, page.items.iter());
    let _holds_report = holds.report_on_drop();
    let admit_until = Instant::now() + PAGE_ADMISSION;
    let report = run_startup_batch(
        page.items.iter(),
        limit,
        || !attempt.current() || Instant::now() >= admit_until,
        |sandbox| attempt.recover(scope, sandbox),
    )
    .await;
    tracing::debug!(
        placement_revision = scope.placement_revision,
        started = report.started,
        settled = report.settled,
        deferred = report.deferred,
        peak = report.peak,
        "scoped binding page processed"
    );
    let after = match startup_page_progress(
        attempt.current(),
        report.error,
        page.items.len(),
        report.settled_prefix,
        report.deferred,
        page.next,
    ) {
        StartupPageProgress::AuthorityLost => return Ok(StartupPage::AuthorityLost),
        StartupPageProgress::Error(error) => return Err(error),
        StartupPageProgress::Retry => return Ok(StartupPage::Retry),
        StartupPageProgress::ContinueAt(index) => Some(page.items[index].id.to_string()),
        StartupPageProgress::Finished(next) => next,
    };
    Ok(StartupPage::Settled {
        next: after.map(|after| ScopedCursor {
            placement_revision: scope.placement_revision,
            after,
        }),
    })
}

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

// formal: blocked — Run the proved row and continuation decisions around each aggregate validation, preserving row-first diagnostic precedence. | reconciliation_loss::startup_page_validates_the_returned_rows_before_the_continuation
pub fn validate_startup_page(
    scope: &WorkScope<'_>,
    request: &PageRequest,
    page: &Page<Sandbox>,
) -> Result<(), SandboxStoreError> {
    let mut previous = request.cursor.as_deref();
    for sandbox in &page.items {
        let id = sandbox.id.as_str();
        if !startup_page_row(
            previous.map(str::as_bytes),
            id.as_bytes(),
            scope,
            sandbox_shard_id(id),
        ) {
            return Err(SandboxStoreError::Corrupt(
                "startup binding page disagrees with its current shard scope".into(),
            ));
        }
        sandbox
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        previous = Some(id);
    }
    if !startup_page_end(
        page.items.len(),
        request.limit,
        previous,
        page.next.as_deref(),
    ) {
        return Err(SandboxStoreError::Corrupt(
            "startup binding page did not advance completely".into(),
        ));
    }
    Ok(())
}

// formal: core — Borrow both exact retained Home projections and every RuntimeBinding field for the proved comparison. | runtime_authority_rules::startup_binding_authority_matches
pub fn same_startup_binding(original: &Sandbox, observed: &Sandbox) -> bool {
    startup_binding_authority_matches(
        StartupBindingAuthority {
            runtime: original.runtime.as_ref().map(retained_binding_evidence),
            suspended: original
                .lifecycle
                .suspended_runtime
                .as_deref()
                .map(retained_binding_evidence),
            home: &sandbox_home_fields(original.lifecycle.home.as_deref()),
        },
        StartupBindingAuthority {
            runtime: observed.runtime.as_ref().map(retained_binding_evidence),
            suspended: observed
                .lifecycle
                .suspended_runtime
                .as_deref()
                .map(retained_binding_evidence),
            home: &sandbox_home_fields(observed.lifecycle.home.as_deref()),
        },
    )
}

// formal: no decision — Borrow each field from the complete stored runtime binding.
fn retained_binding_evidence(binding: &RuntimeBinding) -> RuntimeBindingEvidence<'_> {
    let RuntimeBinding {
        boot_id,
        runtime_id,
        runtime_version,
        provision_generation,
        bound_at,
    } = binding;
    RuntimeBindingEvidence {
        boot: boot_id.as_deref(),
        handle: runtime_id,
        version: runtime_version,
        generation: *provision_generation,
        bound_at,
    }
}

// formal: blocked — Await the original Store confirmation and read the leader again only after confirmation succeeds. | Future and live routing snapshot | reconciliation_confirmation and reconciliation_rank_zero | reconciliation_loss::orphan_confirmation_rereads_leader_only_after_success
pub async fn confirm_orphan_leader<Error, View>(
    confirm: impl Future<Output = Result<bool, Error>>,
    current_leader: impl FnOnce() -> Option<View>,
    conflict: impl Fn() -> Error,
) -> Result<(), Error> {
    use super::reconciliation_loss_rules::reconciliation_confirmation;

    let confirmed = confirm.await?;
    reconciliation_confirmation(confirmed, ()).map_err(|()| conflict())?;
    reconciliation_confirmation(current_leader().is_some(), ()).map_err(|()| conflict())
}

// formal: blocked — Read the original custody page before confirming its live claim, and retain the page only after confirmation. | SandboxStoreError and awaited Store reads | orphan_custody_read | reconciliation_loss::custody_read_checks_the_live_claim_only_for_a_readable_page
pub async fn read_orphan_custody_page<Page>(
    read: impl Future<Output = Result<Page, SandboxStoreError>>,
    confirm: impl Future<Output = Result<(), SandboxStoreError>>,
) -> Result<Option<Page>, SandboxStoreError> {
    use super::reconciliation_loss_rules::{orphan_custody_read, OrphanCustodyFailure};

    let read = read.await.map_err(|error| match error {
        SandboxStoreError::Corrupt(_) => OrphanCustodyFailure::Corrupt,
        other => OrphanCustodyFailure::Other(other),
    });
    let page = orphan_custody_read(read)?;
    if page.is_some() {
        confirm.await?;
    }
    Ok(page)
}

// formal: blocked — Read the current leader only after the Store returns an actual fence. | Future and live routing snapshot | orphan_renewed_fence | reconciliation_loss::orphan_renewal_checks_leader_only_after_a_fence
pub async fn renew_orphan_fence<Error, View>(
    claim: impl Future<Output = Result<Option<u64>, Error>>,
    current_leader: impl FnOnce() -> Option<View>,
) -> Result<Option<u64>, Error> {
    use super::reconciliation_loss_rules::orphan_renewed_fence;

    let Some(renewed) = claim.await? else {
        return Ok(None);
    };
    Ok(orphan_renewed_fence(renewed, current_leader().is_some()))
}
