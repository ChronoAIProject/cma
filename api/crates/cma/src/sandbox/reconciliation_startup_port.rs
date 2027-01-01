//! Bind Sandbox Ops startup recovery to live routing, MongoDB, and the existing publisher.

use super::authority::StartupCheckpoint;
use super::binding_observation::{BindingObservation, Publication};
use super::SandboxReconciler;
use crate::agent_manager::shard_router::DispatchRouting;
use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{Page, PageRequest, ReconciliationSandbox},
        Sandbox, SandboxStoreError,
    },
    SandboxId,
};
use mongodb::{bson::Document, Collection};
#[cfg(test)]
use std::future::Future;
use tokio::{sync::watch, time::Instant};

#[cfg(test)]
use cma_sandbox_ops::reconciliation_startup_targets::binding_concurrency;
use cma_sandbox_ops::sandbox::reconciliation_checkpoint::same_scope;
#[cfg(test)]
use cma_sandbox_ops::sandbox::reconciliation_checkpoint::BINDING_CONCURRENCY;
#[cfg(test)]
use cma_sandbox_ops::sandbox::reconciliation_startup::PAGE_SIZE;
use cma_sandbox_ops::sandbox::{
    reconciliation_startup::{
        apply_startup_status, BindingRecovery, CheckpointPosition, StartupCheckpointPort,
    },
    reconciliation_startup_binding::{ObservedBinding, StartupBindingPort},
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

pub(super) use cma_sandbox_ops::sandbox::reconciliation_startup::StartupPage;

impl BindingObservation<'_> {
    pub(in crate::sandbox::reconciliation) fn apply_status(
        &self,
    ) -> Result<(Publication, Sandbox), SandboxStoreError> {
        apply_startup_status(self.into())
    }
}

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
        let current = || scope_is_current(routing, &scope, shutdown);
        let port = ReconcilerBindingAttempt {
            reconciler: self,
            publisher,
            current: &current,
        };
        let checkpoints = MongoStartupCheckpoint {
            reconciler: self,
            members,
        };
        port.recovery()
            .advance_checkpoint(&scope, &checkpoints)
            .await
    }

    pub(super) async fn recover_binding_page(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<String>>,
        publisher: &dyn ScopedBindingStore,
        shutdown: &watch::Receiver<bool>,
    ) -> Result<StartupPage, SandboxStoreError> {
        let current = || scope_is_current(routing, scope, shutdown);
        let port = ReconcilerBindingAttempt {
            reconciler: self,
            publisher,
            current: &current,
        };
        port.recovery().recover_page(scope, after).await
    }

    #[cfg(test)]
    pub(in crate::sandbox) fn binding_concurrency<'a>(
        &self,
        sandboxes: impl Iterator<Item = &'a Sandbox>,
    ) -> usize {
        binding_concurrency(self.adapter.as_ref(), sandboxes)
    }

    #[cfg(test)]
    pub(super) async fn settle_discovered_binding_page(
        &self,
        scope: &WorkScope<'_>,
        request: &PageRequest,
        discover: impl Future<Output = Result<Page<Sandbox>, SandboxStoreError>>,
        publisher: &dyn ScopedBindingStore,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<StartupPage, SandboxStoreError> {
        let port = ReconcilerBindingAttempt {
            reconciler: self,
            publisher,
            current,
        };
        port.recovery()
            .settle_discovered_page(scope, request, discover)
            .await
    }

    #[cfg(test)]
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
        port.recovery().recover_candidate(scope, sandbox).await
    }
}

struct MongoStartupCheckpoint<'a> {
    reconciler: &'a SandboxReconciler,
    members: &'a Collection<Document>,
}

#[async_trait::async_trait]
impl StartupCheckpointPort for MongoStartupCheckpoint<'_> {
    async fn load(&self, scope: &WorkScope<'_>) -> Result<CheckpointPosition, SandboxStoreError> {
        match StartupCheckpoint::load(self.members, scope).await? {
            StartupCheckpoint::Beginning => Ok(CheckpointPosition::Beginning),
            StartupCheckpoint::After(cursor) => Ok(CheckpointPosition::After(cursor)),
            StartupCheckpoint::Complete => Ok(CheckpointPosition::Complete),
        }
    }

    async fn advance(
        &self,
        scope: &WorkScope<'_>,
        previous: Option<&ScopedCursor<String>>,
        next: Option<&ScopedCursor<String>>,
    ) -> Result<(), SandboxStoreError> {
        let ownership = self
            .reconciler
            .binding_publisher
            .as_ref()
            .and_then(|publisher| publisher.store.agent_ownership.as_deref());
        StartupCheckpoint::advance(self.members, ownership, scope, previous, next).await
    }
}

impl ReconcilerBindingAttempt<'_> {
    fn recovery(&self) -> BindingRecovery<'_> {
        BindingRecovery {
            adapter: self.reconciler.adapter.as_ref(),
            holds: &self.reconciler.binding_holds,
            deployment_id: &self.reconciler.deployment_id,
            port: self,
        }
    }
}

impl<'a> From<&BindingObservation<'a>> for ObservedBinding<'a> {
    fn from(observation: &BindingObservation<'a>) -> Self {
        Self {
            sandbox: observation.sandbox,
            lease: observation.lease,
            generation: observation.generation,
            status: observation.status,
            observed_at: observation.observed_at,
        }
    }
}

struct ReconcilerBindingAttempt<'a> {
    reconciler: &'a SandboxReconciler,
    publisher: &'a dyn ScopedBindingStore,
    current: &'a (dyn Fn() -> bool + Sync),
}

#[async_trait::async_trait]
impl StartupBindingPort for ReconcilerBindingAttempt<'_> {
    fn current(&self) -> bool {
        (self.current)()
    }

    async fn discover(
        &self,
        scope: &WorkScope<'_>,
        request: &ScopedCursor<PageRequest>,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.reconciler
            .store
            .sandbox_runtime_authority_in(scope, request)
            .await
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
    // formal: no decision — Forward every field of the original scoped observation.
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
