//! Bind the document persistence adapter to the host's transaction authority.
use crate::store::transaction_terminal::GuardedTerminal as _;
pub(crate) use cma_documents::mongo_store::{
    decode_record, deletion, MongoDocumentStore, ReclamationWorker, COLLECTION, QUOTA_COLLECTION,
};
use cma_documents::mongo_store::{CommitOutcome, MongoDocumentHooks, MongoDocumentQuotaStore};
use layer2_core::SubjectId;
use mongodb::{bson::Document, error::Result, ClientSession, Collection, Database, IndexModel};
use std::sync::Arc;

struct DocumentHooks;

#[async_trait::async_trait]
impl MongoDocumentHooks for DocumentHooks {
    async fn start_transaction(&self, session: &mut ClientSession) -> Result<()> {
        crate::store::start_transaction(session).await
    }

    async fn commit_transaction(&self, session: &mut ClientSession) -> CommitOutcome {
        crate::store::commit_transaction(session).await
    }

    async fn abort_guarded(&self, session: &mut ClientSession) -> Result<()> {
        session.abort_guarded().await
    }

    async fn commit_guarded(&self, session: &mut ClientSession) -> Result<()> {
        session.commit_guarded().await
    }

    async fn open_barrier(&self, session: &mut ClientSession) -> Result<()> {
        crate::store::transaction_barrier::open(session).await
    }

    async fn fence_recipient(
        &self,
        database: &Database,
        recipient: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool> {
        crate::store::account_deletions::fence_subject_in_session(database, recipient, session)
            .await
    }

    async fn startup_indexes(
        &self,
        collection: &Collection<Document>,
        indexes: Vec<IndexModel>,
    ) -> Result<()> {
        crate::store::schema::startup_indexes(collection, indexes).await
    }
}

pub(crate) fn document_store(database: Database) -> MongoDocumentStore {
    MongoDocumentStore::new(database, Arc::new(DocumentHooks))
}

pub(crate) fn document_quota_store(database: &Database, enabled: bool) -> MongoDocumentQuotaStore {
    MongoDocumentQuotaStore::new(database, enabled, Arc::new(DocumentHooks))
}
