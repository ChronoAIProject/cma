//! Bind the checkpoint publication of Core Store to the application.

use crate::store::agent_ownership::{CapturedFenceError, FenceError};
use cma_core_store::{
    agent_log_segments::transaction_scope::TransactionScope,
    checkpoint_publication::{
        checkpoint_indexes,
        publish::{CheckpointPublication, CheckpointPublicationPort, PublishError},
        PublicationRows,
    },
};
use cma_operation_runner::agent_ownership::member_admission::MemberAdmission;
use layer2_core::{
    sandbox::{
        store::{SandboxCheckpointMutation, SandboxStoreError},
        Agent, Sandbox,
    },
    SandboxId,
};
use mongodb::{bson::Document, ClientSession, Collection};

use super::{
    agent_capacity_recovery::{
        lineage,
        source::{capture_segmented, fence_agent, fence_filter_scoped, sandbox_uses_segments},
    },
    agent_log::scan_complete_log_with_session,
    agent_log_segments::{source_keys::CmaReadPort, StoreLogs},
    agent_log_telemetry::ScanCaller,
    mongo_read_telemetry::Read,
    sandbox_mongo::MongoSandboxStore,
    sandboxes::{read_sandbox, sandbox_replacement_fields},
};

pub(super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(collection, checkpoint_indexes())
        .await
        .map(|_| ())
        .map_err(|error| {
            layer2_core::StoreError::Unavailable(format!("checkpoint indexes: {error}"))
        })
}

pub(super) async fn publish_checkpoint(
    store: &MongoSandboxStore,
    mutation: SandboxCheckpointMutation,
) -> Result<(), SandboxStoreError> {
    CheckpointPublication {
        core: store.core(),
        rows: PublicationRows {
            client: &store.client,
            sandboxes: &store.sandboxes,
            checkpoints: &store.checkpoints,
            read_sandbox,
        },
        manifests: store.checkpoint_objects.manifests(),
        port: &Publisher(store),
    }
    .publish(&mutation)
    .await
}

struct Publisher<'a>(&'a MongoSandboxStore);

impl CheckpointPublicationPort for Publisher<'_> {
    type Application = MongoSandboxStore;
    type Reads = CmaReadPort;
    type Observation = Read;

    fn logs(&self) -> StoreLogs<'_> {
        self.0.logs()
    }

    fn observe_read(collection: &str) -> Read {
        Read::find(collection)
    }

    fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(row)
    }

    fn replacement(sandbox: &Sandbox) -> Result<Vec<Document>, SandboxStoreError> {
        sandbox_replacement_fields(sandbox).map(super::work_lease_update::replacement)
    }

    fn members(&self, mutation: &SandboxCheckpointMutation) -> Vec<String> {
        self.0.checkpoint_fence_members(mutation)
    }

    fn member_admission(&self) -> Option<&MemberAdmission> {
        self.0.member_write_admission()
    }

    async fn uses_segments(&self, sandbox: &SandboxId) -> Result<bool, PublishError> {
        Ok(sandbox_uses_segments(self.0, sandbox).await?)
    }

    async fn fence_work(&self, session: &mut ClientSession) -> Result<(), PublishError> {
        Ok(super::work_publication::fence_transaction(self.0, session).await?)
    }

    async fn fence_owners(
        &self,
        mutation: &SandboxCheckpointMutation,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        Ok(self.0.fence_checkpoint_owners(mutation, session).await?)
    }

    async fn record_saved(
        &self,
        sandbox: &Sandbox,
        previous_revision: u64,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        let saved = super::sandbox_usage::save::record_saved;
        Ok(saved(self.0, session, sandbox, previous_revision).await?)
    }

    async fn scoped_agents(
        &self,
        sandbox: &SandboxId,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Vec<Agent>, PublishError> {
        Ok(lineage::agents(self.0, sandbox, scope).await?)
    }

    async fn scoped_agent_fence(
        &self,
        agent: &Agent,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Document, PublishError> {
        Ok(fence_filter_scoped(self.0, agent, scope).await?)
    }

    async fn scanned_entries(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> Result<u64, PublishError> {
        if let Some(source) = capture_segmented(self.0, agent, session).await? {
            return Ok(source.through());
        }
        let scanned = scan_complete_log_with_session(
            ScanCaller::Checkpoint,
            self.0,
            &agent.id,
            agent.conversation.last_seq,
            session,
            |_| Ok(()),
        )
        .await?;
        Ok(scanned.entry_count())
    }

    async fn fence_agent(
        &self,
        agent: &Agent,
        field: &str,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        Ok(fence_agent(self.0, agent, field, session).await?)
    }
}

impl From<CapturedFenceError> for PublishError {
    fn from(error: CapturedFenceError) -> Self {
        match error {
            CapturedFenceError::NeedMembers(members) => Self::NeedMembers(members),
            CapturedFenceError::Fence(FenceError::Domain(error)) => Self::Domain(error),
            CapturedFenceError::Fence(FenceError::Driver(error)) => Self::Driver(error),
        }
    }
}
