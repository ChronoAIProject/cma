//! Mongo work discovery and fenced lease claims for workspaces.

use cma_core_store::workspace_admission_retry::rules::{
    claimed_removal_outcome, ClaimedOfflineRemoval,
};
use cma_core_store::workspace_operation_custody;
use cma_core_store::workspace_removal_cascade::{self, ChildControls, ClaimedRemoval};
use cma_core_store::workspace_worker_store::due_page::{self, DueKey, DueWorkPage, EmptyDiscovery};
use futures_util::{future::BoxFuture, TryStreamExt as _};
use layer2_core::agent_ownership::{
    DuePage, ScopedCandidate, ScopedCursor, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::ids::WorkspaceId;
use layer2_core::sandbox::store::{
    SandboxStoreError, WorkAuthority, WorkspaceStore, WorkspaceWorkerStore,
};
use layer2_core::sandbox::{Agent, Sandbox, Workspace};
use mongodb::bson::{doc, Bson, Document};

use super::agent_control_receipt::ControlRequest;
use super::sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::work_publication::workspace::{commit_effect, WorkspaceEffect};
use super::work_schema;
use super::workspace_admission::commit::parse_claimed_removal_children;

pub(super) mod orphan;
mod scoped;

#[cfg(test)]
#[derive(Default)]
pub(crate) struct WorkspacePublicationGate {
    pub(crate) entered: tokio::sync::Notify,
    pub(crate) released: tokio::sync::Notify,
}

#[cfg(test)]
tokio::task_local! {
    pub(crate) static WORKSPACE_PUBLICATION_GATE: std::sync::Arc<WorkspacePublicationGate>;
}

fn after_workspace(filter: Document, (ready_at, id): &DueKey) -> Document {
    cma_core_store::workspace_worker_store::scoped_evidence::after_workspace(
        filter,
        ready_at,
        id.as_str(),
    )
}

impl EmptyDiscovery for MongoSandboxStore {
    fn is_known_empty(&self) -> BoxFuture<'_, bool> {
        Box::pin(self.empty_discovery.empty(
            super::empty_discovery::Kind::Workspaces,
            &self.workspaces,
            doc! {"work_pending": true},
        ))
    }

    fn observed(&self, empty: bool) {
        self.empty_discovery
            .observed(super::empty_discovery::Kind::Workspaces, empty);
    }
}

// formal: no decision — Bind the child controls of a Workspace removal to this store.
pub(in crate::store) fn child_controls(
    store: &MongoSandboxStore,
) -> ChildControls<'_, MongoSandboxStore> {
    ChildControls {
        store,
        stop: |store, scope, request, lease| {
            store.stage_workspace_child_control(scope, ControlRequest::Stop(request), lease)
        },
        delete: |store, scope, request, lease| {
            store.stage_workspace_child_control(scope, ControlRequest::Delete(request), lease)
        },
    }
}

#[async_trait::async_trait]
impl WorkspaceWorkerStore for MongoSandboxStore {
    async fn workspace_operation(
        &self,
        workspace: &Workspace,
    ) -> Result<(layer2_core::sandbox::lifecycle::ActiveOpLease, u64), SandboxStoreError> {
        workspace_operation_custody::workspace_operation(self.core(), workspace).await
    }

    // formal: blocked — Forward the claimed initialization to the MongoDB settlement path. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
    async fn reconcile_workspace_initialization(
        &self,
        claimed: &Workspace,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
        adapter: &dyn layer3_adapter::SandboxAdapter,
        deployment: &str,
    ) -> Result<
        cma_operation_runner::workspace::displacement::WorkspaceDisplacement,
        SandboxStoreError,
    > {
        super::work_publication::workspace::displacement::reconcile(
            self, claimed, lease, at, adapter, deployment,
        )
        .await
    }

    // formal: blocked — Settle the exact claimed Workspace in the offline transaction. | Task-local authority and Mongo session | The Core Store classifies the observed terminal row, pending parent or original error. | store::sandbox_operator_mongo_integration_tests::prepare_recovery::guarded_effects::claimed_workspace_removal_settles_paused_and_retired_parents
    async fn settle_offline_workspace_work(
        &self,
        workspace: &Workspace,
        at: String,
    ) -> Result<bool, SandboxStoreError> {
        WorkAuthority::current()?;
        let observed = match self.commit_claimed_workspace_removal(workspace, &at).await {
            Ok(result) => ClaimedOfflineRemoval::Observed(result.status),
            Err(SandboxStoreError::SandboxNotReady) => ClaimedOfflineRemoval::ParentNotReady,
            Err(error) => ClaimedOfflineRemoval::Failed(error),
        };
        claimed_removal_outcome(observed)
    }

    async fn advance_workspace_removal_children(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
    ) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        workspace_removal_cascade::advance(
            &self.client,
            self.core(),
            ClaimedRemoval {
                workspace: claimed,
                parent,
                lease,
                at,
            },
            super::sandboxes::read_sandbox,
            parse_claimed_removal_children,
            child_controls(self),
            |sandbox| self.notify_agent_admitted(sandbox),
        )
        .await
    }

    async fn fence_expired_workspace_effect(
        &self,
        claimed: &Workspace,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    ) -> Result<(), SandboxStoreError> {
        WorkAuthority::current()?;
        super::work_publication::workspace::fence_expired_effect(self, claimed, lease).await
    }

    async fn pin_workspace_effect_target(
        &self,
        claimed: &Workspace,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        parent: &Sandbox,
        removal_agents: &[Agent],
    ) -> Result<(), SandboxStoreError> {
        super::workspace_admission::commit::pin_effect_target(
            self,
            claimed,
            lease,
            parent,
            removal_agents,
        )
        .await
    }

    // formal: blocked — Persist the predecessor Pod with the exact Workspace initialization pin. | MongoDB store port | Forward the original claim and optional provider capture to its transactional writer. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::native_initialization_pins_the_pod_before_sending
    async fn pin_workspace_initialization_target(
        &self,
        claimed: &Workspace,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        parent: &Sandbox,
        pod: Option<&layer3_adapter::RetainedRuntimePod>,
    ) -> Result<(), SandboxStoreError> {
        super::workspace_admission::commit::pin_initialization_target(
            self, claimed, lease, parent, pod,
        )
        .await
    }

    async fn publish_workspace_initialization(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        initialized: Workspace,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        // The publication race commits through a peer before this transaction
        // opens any snapshot or acquires any authority locks.
        #[cfg(test)]
        if let Ok(gate) = WORKSPACE_PUBLICATION_GATE.try_with(Clone::clone) {
            gate.entered.notify_one();
            tokio::time::timeout(std::time::Duration::from_secs(15), gate.released.notified())
                .await
                .expect("publication gate must be released");
        }
        let ready = commit_effect(
            self,
            claimed,
            parent,
            lease,
            WorkspaceEffect::Initialized(Box::new(initialized)),
            at,
        )
        .await?;
        self.notify_agent_admitted(&ready.sandbox_id);
        self.agent_parent_ready.notify_waiters();
        self.access_admitted.notify_one();
        Ok(ready)
    }

    async fn publish_workspace_initialization_discard(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        commit_effect(
            self,
            claimed,
            parent,
            lease,
            WorkspaceEffect::InitializationDiscarded,
            at,
        )
        .await
    }

    async fn publish_workspace_removal(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        commit_effect(self, claimed, parent, lease, WorkspaceEffect::Removed, at).await
    }

    async fn due_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        now: &str,
        after: Option<&ScopedCursor<DueKey>>,
        limit: u16,
    ) -> Result<DuePage<Workspace, DueKey>, SandboxStoreError> {
        self.discover_scoped_workspaces(scope, now, after, limit)
            .await
    }

    async fn claim_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<Workspace>,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.claim_scoped_workspace(scope, candidate, now, lease_expires_at)
            .await
    }

    async fn scope_workspace_publication<'a>(
        &'a self,
        work: std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<bool, SandboxStoreError>> + Send + 'a>,
        >,
    ) -> Result<bool, SandboxStoreError> {
        super::work_publication::scope(self, work).await
    }

    async fn prepared_workspace_completion(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        workspace: &layer2_core::sandbox::Workspace,
    ) -> Result<
        Option<layer2_core::sandbox::store::WorkspacePreparationCompletion>,
        SandboxStoreError,
    > {
        super::native_prepared::completed_workspace(self, sandbox, workspace).await
    }

    async fn due_workspace_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<WorkspaceId>, SandboxStoreError> {
        self.due_workspace_work_after(now, None, limit)
            .await
            .map(|(ids, _)| ids)
    }

    async fn due_workspace_work_after(
        &self,
        now: &str,
        after: Option<&DueKey>,
        limit: u16,
    ) -> Result<DueWorkPage, SandboxStoreError> {
        due_page::due_workspace_page(self.core(), self, now, after, limit).await
    }

    async fn renew_workspace_work(
        &self,
        claimed: &layer2_core::sandbox::Workspace,
        _now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError> {
        super::workspace_admission::commit::renew_workspace_claim(
            self,
            claimed,
            requested_until,
            false,
        )
        .await
        .map(|grant| grant.map(|grant| grant.expires_at))
    }

    async fn renew_workspace_authority(
        &self,
        claimed: &layer2_core::sandbox::Workspace,
        _now: &str,
        requested_until: &str,
    ) -> Result<Option<layer2_core::sandbox::store::WorkLeaseGrant>, SandboxStoreError> {
        super::workspace_admission::commit::renew_workspace_claim(
            self,
            claimed,
            requested_until,
            true,
        )
        .await
    }

    async fn claim_workspace_work(
        &self,
        id: &WorkspaceId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<layer2_core::sandbox::Workspace>, SandboxStoreError> {
        let Some(candidate) =
            workspace_operation_custody::admitted_candidate(self.core(), id).await?
        else {
            // Keep orphan maintenance separate from acquisition of effect custody.
            if !WorkAuthority::active() {
                if let Some(workspace) = self
                    .get_workspace(id)
                    .await?
                    .filter(|workspace| workspace.operation_is_due(&now))
                {
                    self.defer_orphaned_workspace(&workspace).await?;
                }
            }
            return Ok(None);
        };
        let scope = WorkScope {
            member_instance_id: holder,
            protocol: PROTOCOL_VERSION,
            buckets: &[candidate.shard_id],
            placement_revision: candidate.placement_revision,
        };
        self.claim_workspace_work_in(&scope, &candidate, now, lease_expires_at)
            .await
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
