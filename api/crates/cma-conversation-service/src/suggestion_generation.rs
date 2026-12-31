//! Claim a pending suggestion, retain usage and publish only the accepted candidates.

use std::sync::Arc;
use std::time::{Duration, Instant};

use layer2_core::sandbox::suggestions::{
    candidates, unix_millis, SuggestedReply, SuggestedReplySet, SuggestionCompletion,
    SuggestionFailure, SuggestionGenerator, SuggestionObservation, SuggestionSource,
    SuggestionStatus, SuggestionStore, SuggestionUsage, GENERATION_TIMEOUT_SECONDS,
};
use layer2_core::sandbox::AgentReadError;

#[doc(hidden)]
pub mod rules;
use rules::{
    suggestion_elapsed, suggestion_rank, suggestion_result, SuggestionPlan, SuggestionReply,
};

pub struct SuggestionGenerationService {
    store: Arc<dyn SuggestionStore>,
}

impl SuggestionGenerationService {
    // formal: no decision — Retain the supplied suggestion store unchanged.
    pub fn new(store: Arc<dyn SuggestionStore>) -> Arc<Self> {
        Arc::new(Self { store })
    }

    // formal: core — Apply the observed provider outcome to the exact claimed work and publish its ordered replies. | suggestion_generation::rules::suggestion_result, suggestion_generation::rules::suggestion_elapsed, suggestion_generation::rules::suggestion_rank
    pub async fn run_next(
        &self,
        generator: &dyn SuggestionGenerator,
    ) -> Result<bool, AgentReadError> {
        let Some(work) = self.store.claim_suggestions(unix_millis()).await? else {
            return Ok(false);
        };
        let started = Instant::now();
        let generated = tokio::time::timeout(
            Duration::from_secs(GENERATION_TIMEOUT_SECONDS),
            generator.generate(&work),
        )
        .await;
        let elapsed_ms = suggestion_elapsed(started.elapsed().as_millis());
        let reply = match generated {
            Ok(Ok(response)) => SuggestionReply::Response {
                usage: response.usage,
                candidates: candidates(&response.output, &work.context),
            },
            Ok(Err(failure)) => SuggestionReply::Failure(failure),
            Err(_) => SuggestionReply::Timeout,
        };
        let (status, set, usage, failure) = match suggestion_result(reply) {
            SuggestionPlan::Ready { usage, items } => {
                let set = SuggestedReplySet {
                    id: work.id.clone(),
                    viewer_id: work.owner.to_string(),
                    agent_id: work.agent_id.to_string(),
                    answer_id: format!("event:{}", work.scope.answer_sequence),
                    scope: work.scope,
                    source: SuggestionSource {
                        kind: "generated".into(),
                        version: work.strategy_version.clone(),
                    },
                    items: items
                        .into_iter()
                        .enumerate()
                        .map(|(rank, text)| SuggestedReply {
                            id: format!("{}:{rank}", work.id),
                            text,
                            rank: suggestion_rank(rank),
                        })
                        .collect(),
                };
                (SuggestionStatus::Ready, Some(set), usage, None)
            }
            SuggestionPlan::Empty(usage) => (SuggestionStatus::Empty, None, usage, None),
            SuggestionPlan::Invalid(usage) => (
                SuggestionStatus::Failed,
                None,
                usage,
                Some(SuggestionFailure::InvalidResponse),
            ),
            SuggestionPlan::Failed(reason) => (
                SuggestionStatus::Failed,
                None,
                SuggestionUsage::default(),
                Some(reason),
            ),
            SuggestionPlan::TimedOut => (
                SuggestionStatus::Failed,
                None,
                SuggestionUsage::default(),
                Some(SuggestionFailure::Timeout),
            ),
        };
        let observation = SuggestionObservation {
            elapsed_ms,
            usage,
            failure,
        };
        self.store
            .complete_suggestions(
                &work,
                SuggestionCompletion {
                    status,
                    set,
                    observation,
                },
            )
            .await?;
        Ok(true)
    }
}
