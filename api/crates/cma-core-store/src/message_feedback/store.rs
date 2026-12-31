//! Message feedback port over the majority-durable Core Store rows.
use std::sync::Arc;

use async_trait::async_trait;
use layer2_core::sandbox::message_feedback::{
    FeedbackDetails, FeedbackReasonError, FeedbackReasonRequest, MessageFeedback,
    MessageFeedbackStore, MessageVote,
};
use layer2_core::sandbox::task_experience::TaskExperiencePolicy;
use layer2_core::{sandbox::AgentReadError, AgentId, SubjectId};
use mongodb::Database;

use crate::CoreStore;

#[derive(Clone)]
pub struct MongoMessageFeedbackStore {
    core: CoreStore,
    pub writer_policy: Arc<TaskExperiencePolicy>,
}

impl MongoMessageFeedbackStore {
    // formal: no decision — Bind the original database handle and the default writer policy.
    pub fn handles(database: &Database) -> Self {
        Self {
            core: CoreStore::new(database.clone()),
            writer_policy: Arc::default(),
        }
    }
}

#[async_trait]
impl MessageFeedbackStore for MongoMessageFeedbackStore {
    // formal: core — Return the details of the exact qualified row through the proved read scope. | message_feedback::rules::feedback_read_scope
    async fn get(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
    ) -> Result<FeedbackDetails, AgentReadError> {
        self.core.message_feedback(owner, agent, sequence).await
    }

    // formal: core — Pass the unchanged request and the retained writer policy to the proved reason attempt. | message_feedback::rules::feedback_reason_attempt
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

    // formal: core — Pass the exclusive lower and inclusive upper sequence and the limit to the proved list query. | message_feedback::rules::feedback_list_query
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

    // formal: core — Pass the requested vote and the retained writer policy to the proved vote transition. | message_feedback::rules::feedback_vote_retry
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
