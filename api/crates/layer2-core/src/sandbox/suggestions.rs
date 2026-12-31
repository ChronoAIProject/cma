use std::sync::Arc;

use async_trait::async_trait;

use super::{agent_io::AnswerContext, AgentReadError, AgentReadService};
use crate::{AgentId, Caller, SubjectId};

mod context;
mod generation;
mod quality {
    /// Admit generated suggestions against the goal and answer that they follow.
    pub fn candidates(output: &str, context: &super::SuggestionContext) -> Option<Vec<String>> {
        cma_conversation_domain::suggestion_quality::candidates(
            output,
            &context.goal,
            &context.answer,
        )
    }
}
pub use context::{authority_digest, work_from_turn, work_is_current};
pub use generation::*;
pub use quality::candidates;

pub use cma_conversation_domain::suggestions::{
    ReportedSuggestionCost, SuggestedReply, SuggestionContext, SuggestionFailure,
    SuggestionObservation, SuggestionSource, SuggestionStatus, SuggestionUsage,
    GENERATION_TIMEOUT_SECONDS, MAX_CONTEXT_EVENTS, STRATEGY_VERSION,
};

pub type SuggestedReplySet = cma_conversation_domain::suggestions::SuggestedReplySet<AnswerContext>;
pub type SuggestionReading = cma_conversation_domain::suggestions::SuggestionReading<AnswerContext>;
pub type SuggestionWork = cma_conversation_domain::suggestions::SuggestionWork<AnswerContext>;

#[async_trait]
pub trait SuggestionStore: Send + Sync {
    async fn read_suggestions(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        scope: AnswerContext,
    ) -> Result<SuggestionReading, AgentReadError>;
    async fn claim_suggestions(
        &self,
        now_ms: u64,
    ) -> Result<Option<SuggestionWork>, AgentReadError>;
    async fn complete_suggestions(
        &self,
        work: &SuggestionWork,
        completion: SuggestionCompletion,
    ) -> Result<(), AgentReadError>;
}

pub struct SuggestionService {
    reads: Arc<AgentReadService>,
    store: Arc<dyn SuggestionStore>,
}

impl SuggestionService {
    pub fn new(reads: Arc<AgentReadService>, store: Arc<dyn SuggestionStore>) -> Arc<Self> {
        Arc::new(Self { reads, store })
    }

    pub async fn read(
        &self,
        caller: &Caller,
        agent: &AgentId,
        scope: AnswerContext,
    ) -> Result<SuggestionReading, AgentReadError> {
        scope.validate().map_err(|_| AgentReadError::NotFound)?;
        self.reads.read(caller, agent).await?;
        self.store
            .read_suggestions(&caller.subject, agent, scope)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_suggestion_read_stays_running_until_claim_settlement() {
        let mut work = SuggestionWork {
            id: "suggestion".into(),
            owner: SubjectId::new("owner"),
            agent_id: AgentId("agent".into()),
            scope: AnswerContext {
                turn_sequence: 1,
                answer_sequence: 2,
            },
            completed_sequence: 3,
            strategy_version: STRATEGY_VERSION.into(),
            authority: "authority".into(),
            status: SuggestionStatus::Pending,
            context: SuggestionContext {
                goal: "Compare options".into(),
                answer: "A comparison".into(),
                confirmed_resources: Vec::new(),
            },
            set: None,
            created_at_ms: 0,
            started_at_ms: None,
            deadline_ms: None,
            observation: None,
        };

        assert!(work.claim(true, 0));
        let deadline = work.deadline_ms.unwrap();
        assert_eq!(work.reading(true).status, SuggestionStatus::Running);
        assert_eq!(work.reading(false).status, SuggestionStatus::Expired);
        assert!(!work.claim(true, deadline));
        let settled = work.reading(true);
        assert_eq!(settled.status, SuggestionStatus::Failed);
        assert_eq!(
            settled.observation.unwrap().failure,
            Some(SuggestionFailure::Interrupted)
        );
    }
}
