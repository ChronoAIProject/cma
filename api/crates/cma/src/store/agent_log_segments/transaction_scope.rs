//! The rows that are still owned here inside the transaction scope of the Core Store.
use cma_core_store::agent_log_segments::transaction_scope as scope;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, Collection};

use crate::store::agent_control_transaction::delete::AgentDeleteLineage;
use crate::store::agent_log_integrity::TransactionLogError;

pub(in crate::store) mod create_publication;
mod credit_standing;
mod retired_agent;
mod retirement;
mod sandbox_control;

pub(in crate::store) use create_publication::CreateScope;
pub(in crate::store) use credit_standing::CreditScope;
pub(in crate::store) use retired_agent::RetiredAgentScope;
pub(in crate::store) use retirement::RetirementScope;
pub(in crate::store) use sandbox_control::SandboxControlScope;
pub(super) use scope::TransactionIdentity;
pub(crate) use scope::TransactionScope;

/// What the rows that are still owned here do inside the running transaction.
pub(in crate::store) trait StoreScope {
    async fn prepare_workspace_removal(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        id: &layer2_core::WorkspaceId,
        owner: &layer2_core::SubjectId,
        at: &str,
        claimed: Option<&layer2_core::sandbox::Workspace>,
    ) -> Result<
        crate::store::workspace_removal::PreparedWorkspaceRemoval,
        crate::store::workspace_admission::ApplyError,
    >;

    async fn check_lifecycle_fence(
        &mut self,
        collection: &Collection<Document>,
        id: &str,
        fence: u64,
    ) -> Result<
        cma_am_mongo_primitives::guarded::FenceCheck,
        cma_am_mongo_primitives::guarded::GuardedWriteError,
    >;

    async fn publish_sandbox_terminal(
        &mut self,
        phases: &crate::store::sandbox_transactions::MongoSandboxPhases<'_>,
        write: &crate::store::sandbox_transactions::SandboxTerminalWrite,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        crate::store::sandbox_transactions::ApplyError,
    >;

    /// Allocate the companion record before the staged reopen polls it.
    fn record_image_update_reopen_companions<'a>(
        &'a mut self,
        store: &'a crate::store::MongoSandboxStore,
        input: crate::store::sandbox_transactions::atomic_update::pause_handoff::ImageUpdateReopenCompanions<'a>,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<(), crate::store::sandbox_transactions::ApplyError>,
    >;

    async fn stage_active_image_update(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        expected: &layer2_core::sandbox::Sandbox,
        request: crate::store::sandbox_transactions::atomic_update::ActiveImageUpdate<'_>,
        evidence: Option<&layer2_core::sandbox::Sandbox>,
    ) -> Result<
        (
            layer2_core::sandbox::Sandbox,
            layer2_core::sandbox::lifecycle::ActiveOpLease,
            crate::store::sandbox_transactions::atomic_update::ImageUpdateTarget,
        ),
        crate::store::sandbox_transactions::ApplyError,
    >;

    async fn stage_retained_runtime_transition(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Sandbox,
        next: &layer2_core::sandbox::Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        owner_epoch: u64,
    ) -> Result<(), crate::store::sandbox_transactions::ApplyError>;

    async fn prepare_sandbox_maintenance(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        input: crate::store::sandbox_maintenance::transaction::MaintenancePreparation<'_>,
    ) -> Result<
        crate::store::sandbox_maintenance::transaction::MaintenancePlan,
        crate::store::sandbox_maintenance::transaction::ApplyError,
    >;

    async fn fence_ordinary_work(
        &mut self,
        store: &crate::store::MongoSandboxStore,
    ) -> Result<(), crate::store::work_publication::FenceError>;

    async fn control_snapshot(
        &mut self,
        store: &crate::store::sandbox_mongo::MongoSandboxStore,
        target: &layer2_core::sandbox::store::AgentControlTarget,
    ) -> Result<
        crate::store::agent_control_lineage::ControlSnapshot,
        crate::store::agent_control_lineage::LineageError,
    >;

    async fn live_agents(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        sandbox_id: &layer2_core::SandboxId,
        workspace_id: &layer2_core::WorkspaceId,
    ) -> Result<u64, TransactionLogError>;

    async fn retained_reopen_view(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        id: &layer2_core::SandboxId,
        path: layer2_core::sandbox::RetainedReopenPath,
        policy: crate::store::agent_log_integrity::IntegrityFailurePolicy,
    ) -> Result<
        (layer2_core::sandbox::RetainedReopenSnapshot, u64),
        crate::store::sandbox_unpublished_recovery::transaction::ApplyError,
    >;

    async fn retained_reopen_history(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        row: &Document,
        key: &str,
    ) -> Result<
        layer2_core::sandbox::RetainedReopenHistory,
        crate::store::sandbox_unpublished_recovery::transaction::ApplyError,
    >;

    async fn settle_runtime_loss_budget(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxRuntimeLossAgentMutation,
        at: &str,
    ) -> Result<(), TransactionLogError>;

    async fn settle_owner_stop_budget(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Agent,
        at: &str,
    ) -> Result<(), TransactionLogError>;

    async fn record_legacy_agent_control(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        row: &Document,
        input: super::writer_commit::PublicationInput<'_>,
        update: super::writer_commit::AggregateUpdate,
    ) -> Result<
        Option<crate::store::agent_control_transaction::restart_publication::RecordedRestart>,
        crate::store::agent_control_transaction::restart_publication::PublicationError,
    >;

    async fn finish_agent_delete(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        snapshot: &crate::store::agent_control_lineage::ControlSnapshot,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        tombstones: Option<(u64, Vec<crate::store::workspace_removal::IncarnationPath>)>,
        at: &str,
        lineage: AgentDeleteLineage,
    ) -> Result<(), SandboxStoreError>;

    async fn settle_agent_control_admission(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &crate::store::agent_control_lineage::ControlSnapshot,
        next: &layer2_core::sandbox::Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
        admitted_at: i64,
    ) -> Result<(), crate::store::agent_control_transaction::ApplyError>;

    async fn stage_agent_control_claim(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        candidate: &layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>,
        member_instance_id: &str,
        now: std::time::SystemTime,
    ) -> Result<
        Option<crate::store::agent_control_store::StagedAgentControl>,
        crate::store::agent_control_store::StageControlError,
    >;
}

impl StoreScope for TransactionScope<'_> {
    async fn prepare_workspace_removal(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        id: &layer2_core::WorkspaceId,
        owner: &layer2_core::SubjectId,
        at: &str,
        claimed: Option<&layer2_core::sandbox::Workspace>,
    ) -> Result<
        crate::store::workspace_removal::PreparedWorkspaceRemoval,
        crate::store::workspace_admission::ApplyError,
    > {
        crate::store::workspace_removal::prepare_removal(
            store,
            id,
            owner,
            at,
            claimed,
            self.session(),
        )
        .await
    }

    async fn check_lifecycle_fence(
        &mut self,
        collection: &Collection<Document>,
        id: &str,
        fence: u64,
    ) -> Result<
        cma_am_mongo_primitives::guarded::FenceCheck,
        cma_am_mongo_primitives::guarded::GuardedWriteError,
    > {
        cma_am_mongo_primitives::guarded::check_fence(collection, self.session(), id, fence).await
    }

    async fn publish_sandbox_terminal(
        &mut self,
        phases: &crate::store::sandbox_transactions::MongoSandboxPhases<'_>,
        write: &crate::store::sandbox_transactions::SandboxTerminalWrite,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        crate::store::sandbox_transactions::ApplyError,
    > {
        phases
            .publish_terminal_in_session(write, self.session())
            .await
    }

    fn record_image_update_reopen_companions<'a>(
        &'a mut self,
        store: &'a crate::store::MongoSandboxStore,
        input: crate::store::sandbox_transactions::atomic_update::pause_handoff::ImageUpdateReopenCompanions<'a>,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<(), crate::store::sandbox_transactions::ApplyError>,
    > {
        Box::pin(input.record(store, self.session()))
    }

    async fn stage_active_image_update(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        expected: &layer2_core::sandbox::Sandbox,
        request: crate::store::sandbox_transactions::atomic_update::ActiveImageUpdate<'_>,
        evidence: Option<&layer2_core::sandbox::Sandbox>,
    ) -> Result<
        (
            layer2_core::sandbox::Sandbox,
            layer2_core::sandbox::lifecycle::ActiveOpLease,
            crate::store::sandbox_transactions::atomic_update::ImageUpdateTarget,
        ),
        crate::store::sandbox_transactions::ApplyError,
    > {
        store
            .stage_active_image_update(self.session(), expected, request, evidence)
            .await
    }

    async fn stage_retained_runtime_transition(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Sandbox,
        next: &layer2_core::sandbox::Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        owner_epoch: u64,
    ) -> Result<(), crate::store::sandbox_transactions::ApplyError> {
        store
            .stage_retained_runtime_transition(self.session(), current, next, lease, owner_epoch)
            .await
    }

    async fn prepare_sandbox_maintenance(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        input: crate::store::sandbox_maintenance::transaction::MaintenancePreparation<'_>,
    ) -> Result<
        crate::store::sandbox_maintenance::transaction::MaintenancePlan,
        crate::store::sandbox_maintenance::transaction::ApplyError,
    > {
        input.prepare(store, self.session()).await
    }

    async fn fence_ordinary_work(
        &mut self,
        store: &crate::store::MongoSandboxStore,
    ) -> Result<(), crate::store::work_publication::FenceError> {
        crate::store::work_publication::fence_transaction(store, self.session()).await
    }

    async fn control_snapshot(
        &mut self,
        store: &crate::store::sandbox_mongo::MongoSandboxStore,
        target: &layer2_core::sandbox::store::AgentControlTarget,
    ) -> Result<
        crate::store::agent_control_lineage::ControlSnapshot,
        crate::store::agent_control_lineage::LineageError,
    > {
        crate::store::agent_control_lineage::load_control_snapshot(
            store,
            target,
            self.session(),
            false,
        )
        .await
    }

    async fn live_agents(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        sandbox_id: &layer2_core::SandboxId,
        workspace_id: &layer2_core::WorkspaceId,
    ) -> Result<u64, TransactionLogError> {
        use crate::store::shared_child_capacity::{agents, CapacityError};
        agents(store, sandbox_id, workspace_id, self.session())
            .await
            .map_err(|error| match error {
                CapacityError::Domain(error) => error.into(),
                CapacityError::Driver(error) => TransactionLogError::Driver(error),
            })
    }

    async fn retained_reopen_view(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        id: &layer2_core::SandboxId,
        path: layer2_core::sandbox::RetainedReopenPath,
        policy: crate::store::agent_log_integrity::IntegrityFailurePolicy,
    ) -> Result<
        (layer2_core::sandbox::RetainedReopenSnapshot, u64),
        crate::store::sandbox_unpublished_recovery::transaction::ApplyError,
    > {
        use crate::store::sandbox_unpublished_recovery::transaction::NativeFacts;
        let facts = NativeFacts::capture_reopen(store, id, self).await?;
        crate::store::retained_reopen::snapshot_in_transaction(
            store,
            id,
            self.session(),
            &facts,
            path,
            policy,
        )
        .await
    }

    async fn retained_reopen_history(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        row: &Document,
        key: &str,
    ) -> Result<
        layer2_core::sandbox::RetainedReopenHistory,
        crate::store::sandbox_unpublished_recovery::transaction::ApplyError,
    > {
        crate::store::retained_reopen::read_history(store, row, Some(key), self.session(), None)
            .await
    }

    async fn settle_runtime_loss_budget(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxRuntimeLossAgentMutation,
        at: &str,
    ) -> Result<(), TransactionLogError> {
        crate::store::budget::settle_runtime_loss(store, current, change, at, self.session()).await
    }

    async fn settle_owner_stop_budget(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Agent,
        at: &str,
    ) -> Result<(), TransactionLogError> {
        use crate::store::agent_conversation_store::ApplyError;
        crate::store::budget::settle_owner_stop(store, current, at, self.session())
            .await
            .map_err(|error| match error {
                ApplyError::Driver(error) => TransactionLogError::Driver(error),
                ApplyError::Domain(error) => TransactionLogError::Domain(error),
            })
    }

    async fn record_legacy_agent_control(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        row: &Document,
        input: super::writer_commit::PublicationInput<'_>,
        update: super::writer_commit::AggregateUpdate,
    ) -> Result<
        Option<crate::store::agent_control_transaction::restart_publication::RecordedRestart>,
        crate::store::agent_control_transaction::restart_publication::PublicationError,
    > {
        crate::store::agent_control_transaction::restart_publication::record_legacy(
            store,
            self.session(),
            row,
            input,
            update,
        )
        .await
    }

    async fn finish_agent_delete(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        snapshot: &crate::store::agent_control_lineage::ControlSnapshot,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        tombstones: Option<(u64, Vec<crate::store::workspace_removal::IncarnationPath>)>,
        at: &str,
        lineage: AgentDeleteLineage,
    ) -> Result<(), SandboxStoreError> {
        crate::store::agent_control_transaction::delete::settle_delete_companions(
            store,
            self.session(),
            snapshot,
            lease,
            tombstones,
            at,
            lineage,
        )
        .await
    }

    async fn settle_agent_control_admission(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &crate::store::agent_control_lineage::ControlSnapshot,
        next: &layer2_core::sandbox::Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        at: &str,
        admitted_at: i64,
    ) -> Result<(), crate::store::agent_control_transaction::ApplyError> {
        crate::store::agent_control_transaction::stop::settle_control_admission(
            store,
            self.session(),
            current,
            next,
            lease,
            at,
            admitted_at,
        )
        .await
    }

    async fn stage_agent_control_claim(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        candidate: &layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>,
        member_instance_id: &str,
        now: std::time::SystemTime,
    ) -> Result<
        Option<crate::store::agent_control_store::StagedAgentControl>,
        crate::store::agent_control_store::StageControlError,
    > {
        store
            .stage_scoped_agent_control(self.session(), candidate, member_instance_id, now)
            .await
    }
}
