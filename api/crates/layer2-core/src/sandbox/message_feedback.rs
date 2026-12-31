//! Owner feedback is metadata on a durable message, never Agent input.

use std::sync::Arc;

use async_trait::async_trait;

use crate::{AgentId, Caller, SubjectId};

use super::{AgentReadError, AgentReadService};

use cma_conversation_domain::feedback_page::{
    feedback_page_more, valid_feedback_page_limit, valid_feedback_page_row,
};
pub use cma_conversation_domain::message_feedback::{
    FeedbackDetails, FeedbackReason, FeedbackReasonRequest, MessageVote,
};
use cma_conversation_domain::message_feedback::{FeedbackReasonRefusal, FeedbackVersionExhausted};

#[derive(Debug, thiserror::Error)]
pub enum FeedbackReasonError {
    #[error(transparent)]
    Read(#[from] AgentReadError),
    #[error("feedback changed; read the current vote before saving reasons")]
    Conflict,
    #[error("feedback reasons are invalid")]
    Invalid,
}

impl From<FeedbackVersionExhausted> for AgentReadError {
    fn from(error: FeedbackVersionExhausted) -> Self {
        Self::Corrupt(error.to_string())
    }
}

impl From<FeedbackReasonRefusal> for FeedbackReasonError {
    fn from(refusal: FeedbackReasonRefusal) -> Self {
        match refusal {
            FeedbackReasonRefusal::Conflict => Self::Conflict,
            FeedbackReasonRefusal::Invalid => Self::Invalid,
            FeedbackReasonRefusal::Exhausted(error) => Self::Read(error.into()),
        }
    }
}

/// Read the time that a changed vote or saved reasons record.
pub fn feedback_time() -> Result<String, AgentReadError> {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| AgentReadError::Unavailable("feedback clock unavailable".into()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageFeedback {
    pub sequence: u64,
    pub vote: MessageVote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageFeedbackPage {
    pub items: Vec<MessageFeedback>,
    pub next: Option<u64>,
}

/// Records are scoped by the authenticated owner and immutable Agent/message IDs.
/// Implementations must not alter Agent state, logs, commands or runtime work.
#[async_trait]
pub trait MessageFeedbackStore: Send + Sync {
    async fn get(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
    ) -> Result<FeedbackDetails, AgentReadError>;

    async fn set_reasons(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
        request: &FeedbackReasonRequest,
    ) -> Result<FeedbackDetails, FeedbackReasonError>;

    async fn list(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        after: u64,
        through: u64,
        limit: u16,
    ) -> Result<Vec<MessageFeedback>, AgentReadError>;

    /// Replaces the current vote, or removes it for `None`. Repeating a request
    /// has the same effect; concurrent independent requests are last-write-wins.
    async fn set(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        sequence: u64,
        vote: Option<MessageVote>,
    ) -> Result<(), AgentReadError>;
}

pub struct MessageFeedbackService {
    reads: Arc<AgentReadService>,
    store: Arc<dyn MessageFeedbackStore>,
}

impl MessageFeedbackService {
    pub fn new(reads: Arc<AgentReadService>, store: Arc<dyn MessageFeedbackStore>) -> Arc<Self> {
        Arc::new(Self { reads, store })
    }

    pub async fn get(
        &self,
        caller: &Caller,
        agent: &AgentId,
        sequence: u64,
    ) -> Result<FeedbackDetails, AgentReadError> {
        self.reads
            .require_owned_final_answer(caller, agent, sequence)
            .await?;
        self.store.get(&caller.subject, agent, sequence).await
    }

    pub async fn set_reasons(
        &self,
        caller: &Caller,
        agent: &AgentId,
        sequence: u64,
        request: &FeedbackReasonRequest,
    ) -> Result<FeedbackDetails, FeedbackReasonError> {
        self.reads
            .require_owned_final_answer(caller, agent, sequence)
            .await?;
        self.store
            .set_reasons(&caller.subject, agent, sequence, request)
            .await
    }

    pub async fn list(
        &self,
        caller: &Caller,
        agent: &AgentId,
        after: u64,
        limit: u16,
    ) -> Result<MessageFeedbackPage, AgentReadError> {
        let current = self.reads.read(caller, agent).await?;
        if !valid_feedback_page_limit(limit) {
            return Err(AgentReadError::InvalidPage);
        }
        let mut items = self
            .store
            .list(
                &caller.subject,
                agent,
                after,
                current.conversation.last_seq,
                limit + 1,
            )
            .await?;
        let mut previous = after;
        let ordered = items.iter().all(|item| {
            let valid =
                valid_feedback_page_row(previous, item.sequence, current.conversation.last_seq);
            previous = item.sequence;
            valid
        });
        let Some(more) = feedback_page_more(items.len(), limit).filter(|_| ordered) else {
            return Err(AgentReadError::Corrupt(
                "invalid message feedback page".into(),
            ));
        };
        let next = if more {
            items.pop();
            items.last().map(|item| item.sequence)
        } else {
            None
        };
        Ok(MessageFeedbackPage { items, next })
    }

    pub async fn set(
        &self,
        caller: &Caller,
        agent: &AgentId,
        sequence: u64,
        vote: Option<MessageVote>,
    ) -> Result<(), AgentReadError> {
        self.reads
            .require_owned_final_answer(caller, agent, sequence)
            .await?;
        self.store.set(&caller.subject, agent, sequence, vote).await
    }
}
