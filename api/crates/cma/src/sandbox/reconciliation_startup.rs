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
use std::borrow::Cow;
use tokio::{sync::watch, time::Instant};

#[cfg(test)]
use cma_sandbox_ops::reconciliation_startup_targets::binding_concurrency;
use cma_sandbox_ops::sandbox::reconciliation_checkpoint::same_scope;
#[cfg(test)]
use cma_sandbox_ops::sandbox::reconciliation_checkpoint::BINDING_CONCURRENCY;
use cma_sandbox_ops::sandbox::reconciliation_loss_observation::{
    same_startup_binding, settle_startup_page, StartupBindingAttempt,
};

use cma_sandbox_ops::sandbox::reconciliation_startup_binding::{
    recover_binding_attempt, BindingStep, ObservedBinding, StartupBindingPort,
};

#[cfg(test)]
pub(super) mod batch {
    pub(in crate::sandbox::reconciliation) mod tests {
        include!("reconciliation_startup_batch_tests.rs");
    }
}
#[cfg(test)]
#[path = "reconciliation_startup_binding_test_helpers.rs"]
mod binding_test_helpers;
#[cfg(test)]
#[path = "reconciliation_startup_targets_test_helpers.rs"]
pub(super) mod targets;

const PAGE_SIZE: u16 = 32;
const REVISION_CONFLICT_ATTEMPTS: usize = 3;
#[cfg(test)]
use cma_sandbox_ops::sandbox::reconciliation_loss_observation::PAGE_ADMISSION;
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

    #[cfg(test)]
    pub(in crate::sandbox) fn binding_concurrency<'a>(
        &self,
        sandboxes: impl Iterator<Item = &'a Sandbox>,
    ) -> usize {
        binding_concurrency(self.adapter.as_ref(), sandboxes)
    }

    pub(super) async fn settle_discovered_binding_page(
        &self,
        scope: &WorkScope<'_>,
        request: &PageRequest,
        discover: impl Future<Output = Result<Page<Sandbox>, SandboxStoreError>>,
        publisher: &dyn ScopedBindingStore,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<StartupPage, SandboxStoreError> {
        let attempt = ReconcilerBindingAttempt {
            reconciler: self,
            publisher,
            current,
        };
        settle_startup_page(
            self.adapter.as_ref(),
            &self.binding_holds,
            scope,
            request,
            discover,
            &attempt,
        )
        .await
    }

    pub(super) async fn recover_binding_candidate(
        &self,
        scope: &WorkScope<'_>,
        publisher: &dyn ScopedBindingStore,
        sandbox: &Sandbox,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<bool, SandboxStoreError> {
        let port = ReconcilerBindingAttempt {
            reconciler: self,
            publisher,
            current,
        };
        let mut hold = None;
        let mut candidate = Cow::Borrowed(sandbox);
        let mut revision_churn = false;
        for attempt in 1..=REVISION_CONFLICT_ATTEMPTS {
            let step: futures_util::future::BoxFuture<'_, _> = Box::pin(recover_binding_attempt(
                self.adapter.as_ref(),
                &self.binding_holds,
                &self.deployment_id,
                scope,
                &port,
                &candidate,
                &mut hold,
            ));
            match step.await? {
                BindingStep::Settled => return Ok(true),
                BindingStep::AuthorityLost => return Ok(false),
                BindingStep::RevisionConflict { from_publication } => {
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
                    let binding_unchanged = same_startup_binding(sandbox, &row);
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

struct ReconcilerBindingAttempt<'a> {
    reconciler: &'a SandboxReconciler,
    publisher: &'a dyn ScopedBindingStore,
    current: &'a (dyn Fn() -> bool + Sync),
}

#[async_trait::async_trait]
impl StartupBindingAttempt for ReconcilerBindingAttempt<'_> {
    fn current(&self) -> bool {
        (self.current)()
    }

    async fn recover(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        self.reconciler
            .recover_binding_candidate(scope, self.publisher, sandbox, &self.current)
            .await
    }
}

#[async_trait::async_trait]
impl StartupBindingPort for ReconcilerBindingAttempt<'_> {
    fn current(&self) -> bool {
        (self.current)()
    }

    async fn resume_revive(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        self.reconciler
            .reconcile_dispatched_revive(scope, sandbox, &self.current)
            .await
    }

    async fn admit_revive(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        self.reconciler
            .store
            .recover_lost_revive(sandbox, scope)
            .await
    }

    async fn observed_lease(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        self.publisher.observed_lease(scope, sandbox).await
    }

    async fn durable_binding(
        &self,
        id: &SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError> {
        self.reconciler.store.reconciliation_sandbox(id).await
    }

    async fn recover_missing(
        &self,
        scope: &WorkScope<'_>,
        observation: ObservedBinding<'_>,
    ) -> Result<bool, SandboxStoreError> {
        self.reconciler
            .recover_missing(observation.into(), scope)
            .await
    }

    async fn publish(
        &self,
        scope: &WorkScope<'_>,
        observation: ObservedBinding<'_>,
    ) -> Result<Publication, SandboxStoreError> {
        self.publisher
            .publish_binding(scope, observation.into())
            .await
    }

    fn wake_sandbox(&self, id: &SandboxId) {
        self.publisher.wake_sandbox(id);
    }
}

impl<'a> From<ObservedBinding<'a>> for BindingObservation<'a> {
    fn from(observed: ObservedBinding<'a>) -> Self {
        let ObservedBinding {
            sandbox,
            lease,
            generation,
            status,
            observed_at,
        } = observed;
        Self {
            sandbox,
            lease,
            generation,
            status,
            observed_at,
        }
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
