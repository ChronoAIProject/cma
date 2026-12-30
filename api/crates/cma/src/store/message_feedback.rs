use std::sync::Arc;

use async_trait::async_trait;
use cma_core_store::{message_feedback, CoreStore};
use layer2_core::sandbox::message_feedback::{
    FeedbackDetails, FeedbackReasonError, FeedbackReasonRequest, MessageFeedback,
    MessageFeedbackStore, MessageVote,
};
use layer2_core::sandbox::task_experience::TaskExperiencePolicy;
use layer2_core::{sandbox::AgentReadError, AgentId, StoreError, SubjectId};
use mongodb::{bson::Document, Database};

use super::{durability::majority_collection, schema};
pub(super) use message_feedback::COLLECTION;

#[derive(Clone)]
pub(crate) struct MongoMessageFeedbackStore {
    core: CoreStore,
    pub(crate) writer_policy: Arc<TaskExperiencePolicy>,
    #[cfg(test)]
    records: mongodb::Collection<Document>,
}

impl MongoMessageFeedbackStore {
    #[cfg(test)]
    pub(crate) async fn open(database: &Database) -> Result<Self, StoreError> {
        Self::prepare_schema(database).await?;
        Ok(Self::handles(database))
    }

    pub(super) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
        schema::ensure_collections(database, &[COLLECTION]).await?;
        let rows = majority_collection::<Document>(database, COLLECTION);
        schema::startup_indexes(&rows, [message_feedback::index()])
            .await
            .map_err(|_| StoreError::Unavailable("initialize message feedback index".into()))
    }

    pub(super) fn handles(database: &Database) -> Self {
        Self {
            core: CoreStore::new(database.clone()),
            writer_policy: Arc::default(),
            #[cfg(test)]
            records: majority_collection(database, COLLECTION),
        }
    }
}

#[async_trait]
impl MessageFeedbackStore for MongoMessageFeedbackStore {
    async fn get(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
    ) -> Result<FeedbackDetails, AgentReadError> {
        self.core.message_feedback(owner, agent, sequence).await
    }

    async fn set_reasons(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
        request: &FeedbackReasonRequest,
    ) -> Result<FeedbackDetails, FeedbackReasonError> {
        self.core
            .set_message_feedback_reasons(owner, agent, sequence, request, &self.writer_policy)
            .await
    }

    async fn list(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        after: u64,
        through: u64,
        limit: u16,
    ) -> Result<Vec<MessageFeedback>, AgentReadError> {
        self.core
            .list_message_feedback(owner, agent, after, through, limit)
            .await
    }

    async fn set(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
        vote: Option<MessageVote>,
    ) -> Result<(), AgentReadError> {
        self.core
            .set_message_feedback(owner, agent, sequence, vote, &self.writer_policy)
            .await
    }
}

#[cfg(test)]
use {mongodb::bson::doc, serde::Deserialize};

#[cfg(test)]
fn identity(
    owner: &SubjectId,
    agent: &AgentId,
    sequence: u64,
) -> Result<String, layer2_core::profiles::ProfileError> {
    layer2_core::profiles::content_digest(&(owner, agent, sequence))
}

#[cfg(test)]
#[path = "message_feedback_tests.rs"]
mod tests;
