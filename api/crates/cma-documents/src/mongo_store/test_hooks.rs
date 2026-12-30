//! Isolated database fixtures have no live worker or account lifecycle.
use super::{CommitOutcome, MongoDocumentHooks};
use cma_am_mongo_primitives::transactions::{commit_with, CommitFailure, CommitOperation};
use cma_types::SubjectId;
use mongodb::{
    bson::Document,
    error::{Error, Result},
    options::{ReadConcern, WriteConcern},
    ClientSession, Collection, Database, IndexModel,
};

pub(super) struct TestHooks;

struct Commit<'a>(&'a mut ClientSession);

impl CommitOperation for Commit<'_> {
    type Error = Error;
    async fn commit(&mut self) -> std::result::Result<(), CommitFailure<Error>> {
        self.0
            .commit_transaction()
            .await
            .map_err(CommitFailure::from)
    }
}

#[async_trait::async_trait]
impl MongoDocumentHooks for TestHooks {
    async fn start_transaction(&self, session: &mut ClientSession) -> Result<()> {
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .write_concern(WriteConcern::majority())
            .await
    }
    async fn commit_transaction(&self, session: &mut ClientSession) -> CommitOutcome {
        commit_with(&mut Commit(session)).await
    }
    async fn commit_guarded(&self, session: &mut ClientSession) -> Result<()> {
        session.commit_transaction().await
    }
    async fn abort_guarded(&self, session: &mut ClientSession) -> Result<()> {
        session.abort_transaction().await
    }
    async fn open_barrier(&self, _: &mut ClientSession) -> Result<()> {
        Ok(())
    }
    async fn fence_recipient(
        &self,
        _: &Database,
        _: &SubjectId,
        _: &mut ClientSession,
    ) -> Result<bool> {
        Ok(false)
    }
    async fn startup_indexes(
        &self,
        collection: &Collection<Document>,
        indexes: Vec<IndexModel>,
    ) -> Result<()> {
        collection.create_indexes(indexes).await.map(|_| ())
    }
}
