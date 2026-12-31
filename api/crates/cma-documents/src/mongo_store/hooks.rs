//! Host-owned transaction and schema integration for the document collections.
use cma_types::SubjectId;
use mongodb::{bson::Document, error::Result, ClientSession, Collection, Database, IndexModel};

pub type CommitOutcome =
    cma_am_mongo_primitives::transactions::CommitResolution<mongodb::error::Error>;

// formal: no decision — Project the transaction kit outcome to its domain tag.
pub(super) fn commit_state(outcome: CommitOutcome) -> crate::rules::CommitState {
    use crate::rules::CommitState;
    match outcome {
        CommitOutcome::Committed => CommitState::Committed,
        CommitOutcome::Retry(_) => CommitState::Retry,
        CommitOutcome::Unknown(_) => CommitState::Unknown,
        CommitOutcome::Failed(_) => CommitState::Failed,
    }
}

#[async_trait::async_trait]
pub trait MongoDocumentHooks: Send + Sync {
    async fn start_transaction(&self, session: &mut ClientSession) -> Result<()>;
    async fn commit_transaction(&self, session: &mut ClientSession) -> CommitOutcome;
    async fn abort_guarded(&self, session: &mut ClientSession) -> Result<()>;
    async fn commit_guarded(&self, session: &mut ClientSession) -> Result<()>;
    async fn open_barrier(&self, session: &mut ClientSession) -> Result<()>;
    async fn fence_recipient(
        &self,
        database: &Database,
        recipient: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool>;
    async fn startup_indexes(
        &self,
        collection: &Collection<Document>,
        indexes: Vec<IndexModel>,
    ) -> Result<()>;
}
