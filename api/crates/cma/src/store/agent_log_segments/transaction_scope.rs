//! Exclusive transaction lifetime for captured publication proofs.
//!
//! The driver exposes a session id but no transaction number. Never infer
//! transaction identity from the session id or its operation/cluster time.
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, ClientSession, Collection};
use uuid::Uuid;

use crate::store::{agent_log_integrity::TransactionLogError, sandbox_mongo::start_transaction};

pub(in crate::store) mod create_publication;
mod credit_standing;
use cma_core_store::transaction_page as page;
mod retired_agent;
mod retirement;
mod sandbox_control;

pub(crate) struct TransactionScope<'session> {
    session: &'session mut ClientSession,
    identity: TransactionIdentity,
}

/// Only capture code may retain this stamp. It cannot be constructed outside
/// this module, serialized, or substituted with a session id.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct TransactionIdentity {
    session_id: Document,
    nonce: Uuid,
}

impl<'session> TransactionScope<'session> {
    pub(in crate::store) async fn start_agent_control(
        session: &'session mut ClientSession,
    ) -> Result<Self, crate::store::sandbox_mongo::TransactionStartError> {
        use crate::store::sandbox_mongo::{start_transaction_with_phase, WorkFenceAbort};
        start_transaction_with_phase(session, WorkFenceAbort::ConfirmWriteConflict).await?;
        Ok(Self {
            identity: TransactionIdentity::new(session.id().clone()),
            session,
        })
    }

    /// Own a fresh snapshot/majority transaction, borrowing the caller session
    /// exclusively until release. There is deliberately no adopt constructor.
    pub(in crate::store) async fn start(
        session: &'session mut ClientSession,
    ) -> Result<Self, mongodb::error::Error> {
        start_transaction(session).await?;
        Ok(Self {
            identity: TransactionIdentity::new(session.id().clone()),
            session,
        })
    }

    /// Start settlement against a freshly observed offline parent.
    pub(in crate::store) async fn start_workspace_offline_removal(
        session: &'session mut ClientSession,
    ) -> Result<Self, mongodb::error::Error> {
        crate::store::workspace_admission::commit::start_paused_settlement(session).await?;
        Ok(Self {
            identity: TransactionIdentity::new(session.id().clone()),
            session,
        })
    }

    pub(in crate::store) async fn prepare_workspace_removal(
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
            self.session,
        )
        .await
    }

    pub(in crate::store) async fn check_lifecycle_fence(
        &mut self,
        collection: &Collection<Document>,
        id: &str,
        fence: u64,
    ) -> Result<
        cma_am_mongo_primitives::guarded::FenceCheck,
        cma_am_mongo_primitives::guarded::GuardedWriteError,
    > {
        cma_am_mongo_primitives::guarded::check_fence(collection, self.session, id, fence).await
    }

    pub(in crate::store) async fn publish_sandbox_terminal(
        &mut self,
        phases: &crate::store::sandbox_transactions::MongoSandboxPhases<'_>,
        write: &crate::store::sandbox_transactions::SandboxTerminalWrite,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        crate::store::sandbox_transactions::ApplyError,
    > {
        phases
            .publish_terminal_in_session(write, self.session)
            .await
    }

    /// Allocate the companion record before the staged reopen polls it.
    pub(in crate::store) fn record_image_update_reopen_companions<'a>(
        &'a mut self,
        store: &'a crate::store::MongoSandboxStore,
        input: crate::store::sandbox_transactions::atomic_update::pause_handoff::ImageUpdateReopenCompanions<'a>,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<(), crate::store::sandbox_transactions::ApplyError>,
    > {
        Box::pin(input.record(store, self.session))
    }

    pub(in crate::store) async fn stage_active_image_update(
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
            .stage_active_image_update(self.session, expected, request, evidence)
            .await
    }

    pub(in crate::store) async fn stage_retained_runtime_transition(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Sandbox,
        next: &layer2_core::sandbox::Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        owner_epoch: u64,
    ) -> Result<(), crate::store::sandbox_transactions::ApplyError> {
        store
            .stage_retained_runtime_transition(self.session, current, next, lease, owner_epoch)
            .await
    }

    pub(in crate::store) async fn prepare_sandbox_maintenance(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        input: crate::store::sandbox_maintenance::transaction::MaintenancePreparation<'_>,
    ) -> Result<
        crate::store::sandbox_maintenance::transaction::MaintenancePlan,
        crate::store::sandbox_maintenance::transaction::ApplyError,
    > {
        input.prepare(store, self.session).await
    }

    pub(in crate::store) async fn fence_ordinary_work(
        &mut self,
        store: &crate::store::MongoSandboxStore,
    ) -> Result<(), crate::store::work_publication::FenceError> {
        crate::store::work_publication::fence_transaction(store, self.session).await
    }

    pub(in crate::store) async fn control_snapshot(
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
            self.session,
            false,
        )
        .await
    }

    pub(in crate::store) async fn live_agents(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        sandbox_id: &layer2_core::SandboxId,
        workspace_id: &layer2_core::WorkspaceId,
    ) -> Result<u64, TransactionLogError> {
        use crate::store::shared_child_capacity::{agents, CapacityError};
        agents(store, sandbox_id, workspace_id, self.session)
            .await
            .map_err(|error| match error {
                CapacityError::Domain(error) => error.into(),
                CapacityError::Driver(error) => TransactionLogError::Driver(error),
            })
    }

    pub(in crate::store) async fn retained_reopen_view(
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
            self.session,
            &facts,
            path,
            policy,
        )
        .await
    }

    pub(in crate::store) async fn retained_reopen_history(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        row: &Document,
        key: &str,
    ) -> Result<
        layer2_core::sandbox::RetainedReopenHistory,
        crate::store::sandbox_unpublished_recovery::transaction::ApplyError,
    > {
        crate::store::retained_reopen::read_history(store, row, Some(key), self.session, None).await
    }

    pub(in crate::store) async fn settle_runtime_loss_budget(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxRuntimeLossAgentMutation,
        at: &str,
    ) -> Result<(), TransactionLogError> {
        crate::store::budget::settle_runtime_loss(store, current, change, at, self.session).await
    }

    pub(in crate::store) async fn settle_owner_stop_budget(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        current: &layer2_core::sandbox::Agent,
        at: &str,
    ) -> Result<(), TransactionLogError> {
        use crate::store::agent_conversation_store::ApplyError;
        crate::store::budget::settle_owner_stop(store, current, at, self.session)
            .await
            .map_err(|error| match error {
                ApplyError::Driver(error) => TransactionLogError::Driver(error),
                ApplyError::Domain(error) => TransactionLogError::Domain(error),
            })
    }

    pub(in crate::store) async fn record_legacy_agent_control(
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
            self.session,
            row,
            input,
            update,
        )
        .await
    }

    pub(in crate::store) async fn finish_agent_delete(
        &mut self,
        store: &crate::store::MongoSandboxStore,
        snapshot: &crate::store::agent_control_lineage::ControlSnapshot,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        tombstones: Option<(u64, Vec<crate::store::workspace_removal::IncarnationPath>)>,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        crate::store::agent_control_transaction::delete::settle_delete_companions(
            store,
            self.session,
            snapshot,
            lease,
            tombstones,
            at,
        )
        .await
    }

    pub(in crate::store) async fn settle_agent_control_admission(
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
            self.session,
            current,
            next,
            lease,
            at,
            admitted_at,
        )
        .await
    }

    pub(in crate::store) async fn stage_agent_control_claim(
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
            .stage_scoped_agent_control(self.session, candidate, member_instance_id, now)
            .await
    }

    /// Release consumes the scope. The caller may commit/abort and do normal
    /// outcome reconciliation; a later transaction requires a new scope/stamp.
    pub(crate) fn release(self) -> &'session mut ClientSession {
        self.session
    }

    /// Caller-owned reads may join the transaction without obtaining the raw
    /// session or being able to commit, abort or restart it under an old proof.
    pub(in crate::store) async fn find_one(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
    ) -> Result<Option<Document>, mongodb::error::Error> {
        crate::store::stale_turns::find_with_proof_budget(
            collection,
            crate::store::work_schema::for_collection(collection, filter),
            &mut *self.session,
            false,
        )
        .await
    }

    pub(in crate::store) async fn find_projected(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        projection: Document,
    ) -> Result<Option<Document>, mongodb::error::Error> {
        collection
            .find_one(crate::store::work_schema::for_collection(
                collection, filter,
            ))
            .projection(projection)
            .session(&mut *self.session)
            .await
    }

    /// Bounded enumeration in this transaction. No cursor, callback or raw
    /// session escapes; callers cannot change transaction identity mid-read.
    pub(in crate::store) async fn find_page(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        sort: Document,
        limit: u32,
    ) -> Result<Vec<Document>, mongodb::error::Error> {
        self.find_projected_page(collection, filter, sort, limit, None)
            .await
    }

    pub(in crate::store) async fn find_projected_page(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        sort: Document,
        limit: u32,
        projection: Option<Document>,
    ) -> Result<Vec<Document>, mongodb::error::Error> {
        page::validate_limit(limit)?;
        let query = collection
            .find(crate::store::work_schema::for_collection(
                collection, filter,
            ))
            .sort(sort)
            .limit(i64::from(limit))
            .batch_size(limit);
        let query = match projection {
            Some(projection) => query.projection(projection),
            None => query,
        };
        let mut cursor = query.session(&mut *self.session).await?;
        page::collect(cursor.stream(&mut *self.session), limit).await
    }

    pub(in crate::store) async fn update_one(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        update: impl Into<mongodb::options::UpdateModifications>,
    ) -> Result<mongodb::results::UpdateResult, mongodb::error::Error> {
        collection
            .update_one(
                crate::store::work_publication::for_collection(collection, filter)
                    .map_err(mongodb::error::Error::custom)?,
                update,
            )
            .session(&mut *self.session)
            .await
    }

    pub(in crate::store) async fn insert_one(
        &mut self,
        collection: &Collection<Document>,
        document: Document,
    ) -> Result<mongodb::results::InsertOneResult, mongodb::error::Error> {
        collection
            .insert_one(document)
            .session(&mut *self.session)
            .await
    }

    // The segment implementation uses this only for operations in the
    // current transaction. Release consumes the scope before commit or abort.
    pub(super) fn session(&mut self) -> &mut ClientSession {
        self.session
    }

    pub(super) fn identity(&self) -> TransactionIdentity {
        self.identity.clone()
    }

    pub(super) fn require(&self, identity: &TransactionIdentity) -> Result<(), SandboxStoreError> {
        self.identity.require(identity)
    }
}

impl TransactionIdentity {
    fn new(session_id: Document) -> Self {
        Self {
            session_id,
            nonce: Uuid::new_v4(),
        }
    }

    fn require(&self, other: &Self) -> Result<(), SandboxStoreError> {
        if self != other {
            return Err(SandboxStoreError::Unavailable(
                "Agent log proof belongs to another transaction scope".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn later_transaction_on_the_same_session_cannot_reuse_the_proof() {
        let session = doc! { "id": "test-session" };
        let first = TransactionIdentity::new(session.clone());
        let proof = first.clone();
        assert!(first.require(&proof).is_ok());
        let later = TransactionIdentity::new(session);
        assert!(later.require(&proof).is_err());
    }

    #[test]
    fn another_session_cannot_reuse_the_proof_even_with_the_same_nonce() {
        let first = TransactionIdentity::new(doc! { "id": "first" });
        let other = TransactionIdentity {
            session_id: doc! { "id": "other" },
            nonce: first.nonce,
        };
        assert!(other.require(&first).is_err());
    }
}
