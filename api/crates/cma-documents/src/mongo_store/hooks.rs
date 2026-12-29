//! Host-owned transaction and schema integration for the document collections.
use cma_types::SubjectId;
use mongodb::{bson::Document, error::Result, ClientSession, Collection, Database, IndexModel};

pub type CommitOutcome =
    cma_am_mongo_primitives::transactions::CommitResolution<mongodb::error::Error>;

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
