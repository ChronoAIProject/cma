//! Binding recovery runs under lifecycle worker supervision.

use super::authority::StartupCheckpoint;
use super::binding_observation::{BindingObservation, Publication};
use super::{corrupt, SandboxReconciler};
use crate::agent_manager::shard_router::DispatchRouting;
use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{Page, PageRequest, ReconciliationSandbox},
        Sandbox, SandboxStatus, SandboxStoreError,
    },
    sandbox_shard_id, SandboxId,
};
use mongodb::{bson::Document, Collection};
use std::{borrow::Cow, time::Duration};
use tokio::{sync::watch, time::Instant};

use cma_sandbox_ops::reconciliation_startup_batch::run as run_startup_batch;
use cma_sandbox_ops::reconciliation_startup_targets::independent;
use cma_sandbox_ops::sandbox::reconciliation_loss_rules::{
    startup_page_progress, StartupPageProgress,
};

#[cfg(test)]
pub(super) mod batch {
    pub(in crate::sandbox::reconciliation) mod tests {
        include!("reconciliation_startup_batch_tests.rs");
    }
}
#[path = "reconciliation_startup_binding.rs"]
mod binding;
#[cfg(test)]
#[path = "reconciliation_startup_targets_test_helpers.rs"]
pub(super) mod targets;

const BINDING_CONCURRENCY: usize = 8;
const PAGE_SIZE: u16 = 32;
const REVISION_CONFLICT_ATTEMPTS: usize = 3;
const PAGE_ADMISSION: Duration = Duration::from_secs(8);
const PAGE_DISCOVERY: Duration = Duration::from_secs(12);
pub(super) use cma_sandbox_ops::sandbox::reconciliation_loss_observation::{
    bound_store_step, STORE_STEP,
};

#[async_trait::async_trait]
pub(super) trait ScopedBindingStore: Send + Sync {
    /// Capture the admitted operation before starting provider inspection.
    async fn observed_lease(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError>;

    /// Fence membership and confirm the transaction before returning Published.
    async fn publish_binding(
        &self,
        scope: &WorkScope<'_>,
        observation: BindingObservation<'_>,
    ) -> Result<Publication, SandboxStoreError>;

    fn wake_sandbox(&self, id: &SandboxId);
}

impl BindingObservation<'_> {
    /// Decide the publication against the same snapshot whose row and lease were fenced.
    pub(in crate::sandbox::reconciliation) fn apply_status(
        &self,
        next: &mut Sandbox,
    ) -> Result<Publication, SandboxStoreError> {
        let sandbox = self.sandbox;
        if matches!(
            sandbox.status,
            SandboxStatus::Active | SandboxStatus::Pausing
        ) && (!self.status.installation_ready || !self.status.credential_ready)
        {
            return Ok(Publication::Superseded);
        }
        if !sandbox
            .runtime_process_matches(self.status)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
        {
            return Ok(Publication::Superseded);
        }
        let runtime = sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        next.record_runtime_boot(
            runtime,
            self.status,
            layer2_core::rfc3339_at(self.observed_at),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if next == sandbox {
            return Ok(Publication::AlreadyObserved);
        }
        Ok(Publication::Published)
    }
}

pub(super) type StartupPage =
    cma_sandbox_ops::sandbox::reconciliation_loss_rules::StartupPage<ScopedCursor<String>>;

impl SandboxReconciler {
    pub(super) async fn advance_startup_recovery(
        &self,
        routing: &DispatchRouting,
        publisher: &dyn ScopedBindingStore,
        members: &Collection<Document>,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<StartupPage, SandboxStoreError> {
        let Some(view) = routing.snapshot(Instant::now()) else {
            return Ok(StartupPage::AuthorityLost);
        };
        let Some(scope) = view.work_scope() else {
            return Ok(StartupPage::AuthorityLost);
        };
        if !scope_is_current(routing, &scope, shutdown) {
            return Ok(StartupPage::AuthorityLost);
        }
        let position = bound_store_step(
            STORE_STEP,
            "startup checkpoint read",
            StartupCheckpoint::load(members, &scope),
        )
        .await?;
        if !scope_is_current(routing, &scope, shutdown) {
            return Ok(StartupPage::AuthorityLost);
        }
        let after = match &position {
            StartupCheckpoint::Beginning => None,
            StartupCheckpoint::After(cursor) => Some(cursor),
            StartupCheckpoint::Complete => return Ok(StartupPage::Settled { next: None }),
        };
        let page = self
            .recover_binding_page(routing, &scope, after, publisher, shutdown)
            .await?;
        if let StartupPage::Settled { next } = &page {
            if !scope_is_current(routing, &scope, shutdown) {
                return Ok(StartupPage::AuthorityLost);
            }
            let ownership = self
                .binding_publisher
                .as_ref()
                .and_then(|publisher| publisher.store.agent_ownership.as_deref());
            bound_store_step(
                STORE_STEP,
                "startup checkpoint publication",
                StartupCheckpoint::advance(members, ownership, &scope, after, next.as_ref()),
            )
            .await?;
            if !scope_is_current(routing, &scope, shutdown) {
                return Ok(StartupPage::AuthorityLost);
            }
        }
        Ok(page)
    }

    /// Run one bounded page. The supervisor records its next cursor only on
    /// settlement and retains the current cursor on failure or interrupted drain.
    pub(super) async fn recover_binding_page(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<String>>,
        publisher: &dyn ScopedBindingStore,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<StartupPage, SandboxStoreError> {
        let current = || scope_is_current(routing, scope, shutdown);
        if !current() || after.is_some_and(|after| !scope.accepts_cursor(after)) {
            return Ok(StartupPage::AuthorityLost);
        }
        let request = ScopedCursor {
            placement_revision: scope.placement_revision,
            after: PageRequest::new(PAGE_SIZE, after.map(|after| after.after.clone()))?,
        };
        self.settle_discovered_binding_page(
            scope,
            &request.after,
            self.store.sandbox_runtime_authority_in(scope, &request),
            publisher,
            &current,
        )
        .await
    }

    pub(in crate::sandbox) fn binding_concurrency<'a>(
        &self,
        sandboxes: impl Iterator<Item = &'a Sandbox>,
    ) -> usize {
        match independent(sandboxes) {
            Ok(handles)
                if self
                    .adapter
                    .startup_binding_headroom(&handles)
                    .is_some_and(|capacity| capacity >= handles.len()) =>
            {
                BINDING_CONCURRENCY
            }
            _ => 1,
        }
    }

    pub(super) async fn settle_discovered_binding_page(
        &self,
        scope: &WorkScope<'_>,
        request: &PageRequest,
        discover: impl Future<Output = Result<Page<Sandbox>, SandboxStoreError>>,
        publisher: &dyn ScopedBindingStore,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<StartupPage, SandboxStoreError> {
        let page = bound_store_step(PAGE_DISCOVERY, "startup binding discovery", discover).await?;
        if !current() {
            return Ok(StartupPage::AuthorityLost);
        }
        validate_page(scope, request, &page)?;
        let limit = self.binding_concurrency(page.items.iter());
        let _holds_report = self.binding_holds.report_on_drop();
        let admit_until = Instant::now() + PAGE_ADMISSION;
        let report = run_startup_batch(
            page.items.iter(),
            limit,
            || !current() || Instant::now() >= admit_until,
            |sandbox| self.recover_binding_candidate(scope, publisher, sandbox, current),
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
            current(),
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

    pub(super) async fn recover_binding_candidate(
        &self,
        scope: &WorkScope<'_>,
        publisher: &dyn ScopedBindingStore,
        sandbox: &Sandbox,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        let mut hold = None;
        let mut candidate = Cow::Borrowed(sandbox);
        let mut revision_churn = false;
        for attempt in 1..=REVISION_CONFLICT_ATTEMPTS {
            let step: futures_util::future::BoxFuture<'_, _> = Box::pin(
                self.recover_binding_attempt(scope, publisher, &candidate, current, &mut hold),
            );
            match step.await? {
                binding::BindingStep::Settled => return Ok(true),
                binding::BindingStep::AuthorityLost => return Ok(false),
                binding::BindingStep::RevisionConflict { from_publication } => {
                    if !current() {
                        return Ok(false);
                    }
                    let previous_revision = candidate.revision;
                    let ReconciliationSandbox::Present(row) = bound_store_step(
                        STORE_STEP,
                        "startup binding refresh read",
                        self.store.reconciliation_sandbox(&sandbox.id),
                    )
                    .await?
                    else {
                        if let Some(hold) = hold.take() {
                            hold.complete();
                        }
                        return Ok(true);
                    };
                    if !current() {
                        return Ok(false);
                    }
                    if row.id != sandbox.id
                        || scope
                            .buckets
                            .binary_search(&sandbox_shard_id(row.id.as_str()))
                            .is_err()
                    {
                        return Err(corrupt(
                            "startup binding refresh disagrees with its current shard scope",
                        ));
                    }
                    row.validate()
                        .map_err(|error| corrupt(&error.to_string()))?;
                    if let Some(hold) = &hold {
                        hold.observe(&row, &[]);
                    }
                    let binding_unchanged = row.runtime == sandbox.runtime
                        && row.lifecycle.suspended_runtime == sandbox.lifecycle.suspended_runtime
                        && row.lifecycle.home == sandbox.lifecycle.home;
                    let revision_advanced = row.revision > previous_revision;
                    if (from_publication && !revision_advanced) || !binding_unchanged {
                        break;
                    }
                    if attempt == REVISION_CONFLICT_ATTEMPTS {
                        revision_churn = revision_advanced;
                        break;
                    }
                    candidate = Cow::Owned(*row);
                }
            }
        }
        if let Some(hold) = hold.take() {
            if revision_churn {
                hold.revision_raced();
            } else {
                hold.raced();
            }
        }
        Ok(true)
    }
}

pub(super) fn scope_is_current(
    routing: &DispatchRouting,
    scope: &WorkScope<'_>,
    shutdown: &watch::Receiver<bool>,
) -> bool {
    !*shutdown.borrow()
        && routing.snapshot(Instant::now()).is_some_and(|view| {
            view.work_scope()
                .is_some_and(|active| same_scope(scope, &active))
        })
}

fn same_scope(left: &WorkScope<'_>, right: &WorkScope<'_>) -> bool {
    left.member_instance_id == right.member_instance_id
        && left.protocol == right.protocol
        && left.placement_revision == right.placement_revision
        && left.buckets == right.buckets
}

fn validate_page(
    scope: &WorkScope<'_>,
    request: &PageRequest,
    page: &Page<Sandbox>,
) -> Result<(), SandboxStoreError> {
    let mut previous = request.cursor.as_deref();
    for sandbox in &page.items {
        let id = sandbox.id.as_str();
        if previous.is_some_and(|previous| previous >= id)
            || scope.buckets.binary_search(&sandbox_shard_id(id)).is_err()
        {
            return Err(corrupt(
                "startup binding page disagrees with its current shard scope",
            ));
        }
        sandbox
            .validate()
            .map_err(|error| corrupt(&error.to_string()))?;
        previous = Some(id);
    }
    if page.items.len() > usize::from(request.limit)
        || page
            .next
            .as_deref()
            .is_some_and(|next| page.items.is_empty() || previous != Some(next))
    {
        return Err(corrupt("startup binding page did not advance completely"));
    }
    Ok(())
}

#[cfg(test)]
mod b6b_mongo_contracts {
    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn home_inventory_spans_attempts_and_exposes_only_a_complete_set() {
        super::targets::mongo_fixture::multi_route_inventory().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn held_binding_keeps_its_home_while_independent_orphan_cleanup_continues() {
        super::targets::mongo_fixture::held_home_inventory().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_only_rank_zero_accepts_fresh_complete_global_home_inventory() {
        super::targets::mongo_fixture::leader_change_inventory().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn shutdown_joins_started_bindings_without_admitting_more() {
        super::batch::tests::mongo_fixture::exercise_startup_page(true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_startup_yields_pages_after_readiness_and_revalidates_epoch() {
        super::batch::tests::mongo_fixture::exercise_startup_page(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_mongo_stale_binding_observation_cannot_replace_current_home() {
        super::super::authority::binding_fixture::exercise_binding_publication(true, false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_standalone_publishes_under_the_sandbox_fence_without_a_member() {
        super::super::authority::binding_fixture::exercise_binding_publication(false, false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn b6b_ambiguous_binding_commit_is_confirmed_from_mongo() {
        super::super::authority::binding_fixture::exercise_binding_publication(true, true).await;
    }
}
