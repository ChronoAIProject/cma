use cma_conversation_domain::feedback::{
    plan_feedback_reasons, plan_feedback_vote, FeedbackReasonPlan, FeedbackVotePlan,
};
use serde::{Deserialize, Serialize};

use super::{AgentReadError, FeedbackReason, FeedbackReasonRequest, MessageVote};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedbackDetails {
    pub vote: Option<MessageVote>,
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub reasons: Vec<FeedbackReason>,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub last_request: Option<FeedbackReasonRequest>,
}

#[derive(Debug, thiserror::Error)]
pub enum FeedbackReasonError {
    #[error(transparent)]
    Read(#[from] AgentReadError),
    #[error("feedback changed; read the current vote before saving reasons")]
    Conflict,
    #[error("feedback reasons are invalid")]
    Invalid,
}

impl FeedbackDetails {
    pub fn with_vote(&self, vote: Option<MessageVote>) -> Result<Self, AgentReadError> {
        match plan_feedback_vote(self.vote, vote, self.version) {
            FeedbackVotePlan::Keep => Ok(self.clone()),
            FeedbackVotePlan::Replace { version } => Ok(Self {
                vote,
                version,
                updated_at: Some(timestamp()?),
                ..Self::default()
            }),
            FeedbackVotePlan::VersionExhausted => Err(feedback_version_exhausted()),
        }
    }

    pub fn with_reasons(
        &self,
        request: &FeedbackReasonRequest,
    ) -> Result<Self, FeedbackReasonError> {
        match plan_feedback_reasons(self.vote, self.version, self.last_request.as_ref(), request) {
            FeedbackReasonPlan::Invalid => Err(FeedbackReasonError::Invalid),
            FeedbackReasonPlan::Conflict => Err(FeedbackReasonError::Conflict),
            FeedbackReasonPlan::Replay => Ok(self.clone()),
            FeedbackReasonPlan::Replace { version } => Ok(Self {
                vote: self.vote,
                version,
                reasons: request.reasons.clone(),
                comment: request.comment.clone(),
                updated_at: Some(timestamp()?),
                last_request: Some(request.clone()),
            }),
            FeedbackReasonPlan::VersionExhausted => Err(feedback_version_exhausted().into()),
        }
    }
}

fn feedback_version_exhausted() -> AgentReadError {
    AgentReadError::Corrupt("feedback version exhausted".into())
}

fn timestamp() -> Result<String, AgentReadError> {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| AgentReadError::Unavailable("feedback clock unavailable".into()))
}
