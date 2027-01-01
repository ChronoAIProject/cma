use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{agent_io::AnswerContext, AgentReadError, AgentReadService};
use crate::{AgentId, Caller, SubjectId};
use cma_sandbox_domain::suggestion::{
    suggestion_claim, suggestion_result, SuggestionClaim, SuggestionResult, SuggestionState,
    SuggestionStep,
};

mod context;
mod generation;
mod quality;
pub use context::work_is_current;
pub use context::{authority_digest, work_from_turn, SuggestionContext, MAX_CONTEXT_EVENTS};
pub use generation::*;

pub const STRATEGY_VERSION: &str = "contextual-v3";
pub const GENERATION_TIMEOUT_SECONDS: u64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SuggestedReplySet {
    pub id: String,
    pub viewer_id: String,
    pub agent_id: String,
    pub answer_id: String,
    pub scope: AnswerContext,
    pub source: SuggestionSource,
    pub items: Vec<SuggestedReply>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestionSource {
    pub kind: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestedReply {
    pub id: String,
    pub text: String,
    pub rank: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionStatus {
    Pending,
    Running,
    Ready,
    Empty,
    Failed,
    Expired,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionReading {
    pub status: SuggestionStatus,
    pub set: Option<SuggestedReplySet>,
    pub observation: Option<SuggestionObservation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionWork {
    pub id: String,
    pub owner: SubjectId,
    pub agent_id: AgentId,
    pub scope: AnswerContext,
    pub completed_sequence: u64,
    pub strategy_version: String,
    pub authority: String,
    pub status: SuggestionStatus,
    pub context: SuggestionContext,
    pub set: Option<SuggestedReplySet>,
    pub created_at_ms: u64,
    pub started_at_ms: Option<u64>,
    pub deadline_ms: Option<u64>,
    pub observation: Option<SuggestionObservation>,
}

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

impl SuggestionWork {
    // formal: blocked — Show the recorded state, or that the answer is no longer the last one. | Layer 2 record without a verified export | Decided by cma_sandbox_domain::suggestion::suggestion_result. | sandbox::suggestions::tests::late_suggestion_read_stays_running_until_claim_settlement
    pub fn reading(&self, current: bool) -> SuggestionReading {
        // Deadline settlement belongs to the claim path. A still-running
        // claim can publish a result, so a read must keep it observable.
        let (status, set) = shown(current, self.status, || self.set.clone());
        SuggestionReading {
            status,
            set,
            observation: self.observation.clone(),
        }
    }

    // formal: blocked — Record the claim, the interruption or the end of this suggestion, and say whether it is generated now. | Layer 2 record without a verified export | Decided by cma_sandbox_domain::suggestion::suggestion_claim. | sandbox::suggestions::tests::a_claim_records_its_one_step
    pub fn claim(&mut self, current: bool, now_ms: u64) -> bool {
        let step = suggestion_claim(
            SuggestionClaim {
                state: match self.status {
                    SuggestionStatus::Pending => SuggestionState::Pending,
                    SuggestionStatus::Running => SuggestionState::Running,
                    SuggestionStatus::Ready
                    | SuggestionStatus::Empty
                    | SuggestionStatus::Failed
                    | SuggestionStatus::Expired
                    | SuggestionStatus::Unavailable => SuggestionState::Settled,
                },
                deadline_ms: self.deadline_ms,
                created_at_ms: self.created_at_ms,
                current,
                supported: self.strategy_version == STRATEGY_VERSION,
            },
            now_ms,
        );
        match step {
            SuggestionStep::Keep => {}
            SuggestionStep::Interrupt => {
                self.status = SuggestionStatus::Failed;
                self.observation = Some(SuggestionObservation {
                    elapsed_ms: now_ms.saturating_sub(self.started_at_ms.unwrap_or(now_ms)),
                    failure: Some(SuggestionFailure::Interrupted),
                    usage: SuggestionUsage::default(),
                });
            }
            SuggestionStep::Expire => self.status = SuggestionStatus::Expired,
            SuggestionStep::Generate => {
                self.status = SuggestionStatus::Running;
                self.started_at_ms = Some(now_ms);
                self.deadline_ms = Some(now_ms + (GENERATION_TIMEOUT_SECONDS + 10) * 1000);
            }
        }
        step == SuggestionStep::Generate
    }

    // formal: blocked — Record the observation and the result that a reader may see. | Layer 2 record without a verified export | Decided by cma_sandbox_domain::suggestion::suggestion_result. | sandbox::suggestions::tests::a_result_keeps_its_replies_only_when_it_is_ready
    pub fn complete(&mut self, current: bool, completion: SuggestionCompletion) {
        self.observation = Some(completion.observation);
        (self.status, self.set) = shown(current, completion.status, || completion.set);
    }
}

// formal: blocked — Name the state of a suggestion and its replies. | Layer 2 record without a verified export | Decided by cma_sandbox_domain::suggestion::suggestion_result. | sandbox::suggestions::tests::a_result_keeps_its_replies_only_when_it_is_ready
fn shown(
    current: bool,
    status: SuggestionStatus,
    replies: impl FnOnce() -> Option<SuggestedReplySet>,
) -> (SuggestionStatus, Option<SuggestedReplySet>) {
    match suggestion_result(current, status == SuggestionStatus::Ready) {
        SuggestionResult::Expired => (SuggestionStatus::Expired, None),
        SuggestionResult::WithoutReplies => (status, None),
        SuggestionResult::WithReplies => (status, replies()),
    }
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

    fn waiting() -> SuggestionWork {
        SuggestionWork {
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
        }
    }

    fn completion(status: SuggestionStatus) -> SuggestionCompletion {
        let work = waiting();
        SuggestionCompletion {
            status,
            set: Some(SuggestedReplySet {
                id: "set".into(),
                viewer_id: work.owner.0,
                agent_id: work.agent_id.0,
                answer_id: "answer".into(),
                scope: work.scope,
                source: SuggestionSource {
                    kind: "model".into(),
                    version: STRATEGY_VERSION.into(),
                },
                items: Vec::new(),
            }),
            observation: SuggestionObservation {
                elapsed_ms: 7,
                usage: SuggestionUsage::default(),
                failure: None,
            },
        }
    }

    #[test]
    fn a_claim_records_its_one_step() {
        let mut work = waiting();
        assert!(work.claim(true, 5));
        assert_eq!(work.status, SuggestionStatus::Running);
        assert_eq!(work.started_at_ms, Some(5));
        assert_eq!(work.deadline_ms, Some(70_005));
        // A running suggestion is not generated a second time.
        let running = work.clone();
        assert!(!work.claim(true, 70_004));
        assert_eq!(work, running);
        assert!(!work.claim(true, 70_005));
        assert_eq!(work.status, SuggestionStatus::Failed);
        assert_eq!(work.observation.as_ref().unwrap().elapsed_ms, 70_000);

        let mut foreign = waiting();
        foreign.strategy_version = "other".into();
        for (mut work, current, now) in [
            (waiting(), false, 0),
            (waiting(), true, 120_001),
            (foreign, true, 0),
        ] {
            assert!(!work.claim(current, now));
            assert_eq!(work.status, SuggestionStatus::Expired);
            assert!(work.started_at_ms.is_none() && work.deadline_ms.is_none());
        }
        for status in [
            SuggestionStatus::Ready,
            SuggestionStatus::Empty,
            SuggestionStatus::Failed,
            SuggestionStatus::Expired,
            SuggestionStatus::Unavailable,
        ] {
            let mut work = SuggestionWork {
                status,
                deadline_ms: Some(0),
                ..waiting()
            };
            assert!(!work.claim(true, 1));
            assert_eq!(work.status, status);
            assert!(work.observation.is_none());
        }
    }

    #[test]
    fn a_result_keeps_its_replies_only_when_it_is_ready() {
        for (current, status, shown, replies) in [
            (true, SuggestionStatus::Ready, SuggestionStatus::Ready, true),
            (
                true,
                SuggestionStatus::Empty,
                SuggestionStatus::Empty,
                false,
            ),
            (
                true,
                SuggestionStatus::Failed,
                SuggestionStatus::Failed,
                false,
            ),
            (
                false,
                SuggestionStatus::Ready,
                SuggestionStatus::Expired,
                false,
            ),
        ] {
            let mut work = waiting();
            work.complete(current, completion(status));
            assert_eq!(work.status, shown);
            assert_eq!(work.set.is_some(), replies);
            assert_eq!(work.observation.as_ref().unwrap().elapsed_ms, 7);
            let reading = work.reading(true);
            assert_eq!((reading.status, reading.set.is_some()), (shown, replies));
            let late = work.reading(false);
            assert_eq!(late.status, SuggestionStatus::Expired);
            assert!(late.set.is_none());
        }
    }

    #[test]
    fn late_suggestion_read_stays_running_until_claim_settlement() {
        let mut work = waiting();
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
