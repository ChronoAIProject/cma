//! Application ports for the retained runtime loss driver.
use super::*;
use cma_sandbox_ops::sandbox::{
    reconciliation_loss_observation::{
        self, BindingPagePort, LossRecoveryStore, LossTarget, RegisteredLossRecovery,
    },
    reconciliation_loss_rules::StartupPage,
};
use layer2_core::agent_ownership::{ScopedCursor, WorkScope};

#[async_trait::async_trait]
impl LossRecoveryStore for SandboxReconciler {
    fn check_current_sandbox(&self, id: &SandboxId) -> Result<(), SandboxStoreError> {
        SandboxReconciler::check_current_sandbox(self, id)
    }

    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        self.store.recover_runtime_loss(request).await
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

#[async_trait::async_trait]
impl RegisteredLossRecovery for BindingPublisher {
    async fn recover_registered_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
        scope: &WorkScope<'_>,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        self.store
            .recover_registered_runtime_loss(request, scope)
            .await
    }
}

struct PagePort<'a> {
    reconciler: &'a SandboxReconciler,
    routing: &'a DispatchRouting,
    scope: &'a WorkScope<'a>,
    publisher: binding_observation::MongoBindingPublisher<'a>,
    members: &'a mongodb::Collection<Document>,
    shutdown: &'a tokio::sync::watch::Receiver<bool>,
}

#[async_trait::async_trait]
impl BindingPagePort for PagePort<'_> {
    async fn advance_startup_recovery(
        &self,
    ) -> Result<StartupPage<ScopedCursor<String>>, SandboxStoreError> {
        self.reconciler
            .advance_startup_recovery(self.routing, &self.publisher, self.members, self.shutdown)
            .await
    }

    async fn recover_binding_page(
        &self,
        cursor: Option<&ScopedCursor<String>>,
    ) -> Result<StartupPage<ScopedCursor<String>>, SandboxStoreError> {
        self.reconciler
            .recover_binding_page(
                self.routing,
                self.scope,
                cursor,
                &self.publisher,
                self.shutdown,
            )
            .await
    }
}

impl SandboxReconciler {
    pub(in crate::sandbox::reconciliation) async fn recover_missing(
        &self,
        observation: binding_observation::BindingObservation<'_>,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        let publisher = self.binding_publisher.as_ref().map(|publisher| {
            (
                publisher as &dyn RegisteredLossRecovery,
                publisher.registered_membership,
            )
        });
        reconciliation_loss_observation::recover_missing(
            self.adapter.as_ref(),
            self,
            publisher,
            LossTarget {
                sandbox: observation.sandbox,
                lease: observation.lease,
                observed_at: observation.observed_at,
            },
            scope,
        )
        .await
    }

    pub(super) async fn scoped_binding_page(
        &self,
        view: &ShardView,
        cursor: Option<&ScopedCursor<String>>,
        shutdown: &tokio::sync::watch::Receiver<bool>,
    ) -> Result<StartupPage<ScopedCursor<String>>, SandboxStoreError> {
        let scope = view.work_scope().ok_or(SandboxStoreError::Conflict)?;
        let source = self
            .binding_publisher
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let routing = self.routing.as_ref().ok_or(SandboxStoreError::Conflict)?;
        let (client, sandboxes, members) = source.store.reconciliation_collections();
        let port = PagePort {
            reconciler: self,
            routing,
            scope: &scope,
            publisher: binding_observation::MongoBindingPublisher {
                client,
                sandboxes,
                members: source.registered_membership.then_some(&members),
                ownership: source.store.agent_ownership.as_deref(),
                routing,
                shutdown,
                sandbox_admitted: &source.store.sandbox_admitted,
            },
            members: &members,
            shutdown,
        };
        reconciliation_loss_observation::scoped_binding_page(
            &port,
            &self.startup_revision,
            scope.placement_revision,
            source.registered_membership,
            cursor,
        )
        .await
    }
}

#[cfg(test)]
#[path = "reconciliation_fixture.rs"]
mod retained_fixture_entry;
