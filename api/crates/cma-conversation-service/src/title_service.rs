//! Claim-before-call orchestration for write-once agent titles.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::ids::AgentId;
use layer2_core::now_rfc3339;

mod custody;
#[doc(hidden)]
pub mod rules;

#[cfg(test)]
mod title_effect_tests;
#[cfg(test)]
mod title_service_tests;

use layer2_core::sandbox::store::{Page, PageRequest};
use layer2_core::sandbox::{
    AgentTitle, AgentTitleClaim, AgentTitleClaimMode, AgentTitleClaimRequest,
    AgentTitleEffectState, AgentTitleGenerationContext, AgentTitleGenerationRequest,
    AgentTitleGenerator, AgentTitleSource, AgentTitleStore, AgentTitleStoreError,
    AgentTitleTranscript, SetAgentTitleOutcome, StoredAgentTitle, AGENT_TITLE_ATTEMPTS,
    AGENT_TITLE_CALL_TIMEOUT_SECONDS, AGENT_TITLE_CLAIM_SECONDS, AGENT_TITLE_MAX_ATTEMPTS,
};
pub use rules::AgentTitleOutcome;
use rules::{
    title_completion, title_holder, title_plan, title_replaced, title_retry, title_transcript, TitleAttempt,
    TitleEvidence, TitleMode, TitleOrigin, TitlePlan, TitlePublication, TitleRetry,
};

// The legacy path permits one provider call per claim and three attempts across claims.
const _: () = assert!(AGENT_TITLE_ATTEMPTS == 1 && AGENT_TITLE_MAX_ATTEMPTS == 3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AgentTitleServiceError {
    #[error("invalid agent title coordination holder")]
    InvalidHolder,
    #[error("agent title store returned inconsistent first-turn evidence")]
    InconsistentEvidence,
    #[error("agent title generation is temporarily unavailable")]
    GenerationUnavailable,
    #[error("agent title provider effect is unresolved; redispatch is forbidden")]
    EffectUnknown,
    #[error(transparent)]
    Budget(layer2_core::budget::BudgetError),
    #[error(transparent)]
    Store(#[from] AgentTitleStoreError),
}

pub struct AgentTitleService {
    store: Arc<dyn AgentTitleStore>,
    coordination_holder: String,
}

impl AgentTitleService {
    // formal: core — Validate the exact holder before retaining the store. | title_service::rules::title_holder
    pub fn new<S>(
        store: Arc<S>,
        coordination_holder: impl Into<String>,
    ) -> Result<Arc<Self>, AgentTitleServiceError>
    where
        S: AgentTitleStore + 'static,
    {
        let coordination_holder = coordination_holder.into();
        if !title_holder(&coordination_holder) {
            return Err(AgentTitleServiceError::InvalidHolder);
        }
        Ok(Arc::new(Self {
            store,
            coordination_holder,
        }))
    }

    // formal: no decision — Pass the page unchanged to the store and forward its result.
    pub async fn candidates(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AgentId>, AgentTitleServiceError> {
        self.store
            .agent_title_candidates(page)
            .await
            .map_err(Into::into)
    }

    // formal: no decision — Read the requested Agent title and forward its result.
    pub async fn title(
        &self,
        id: &AgentId,
    ) -> Result<Option<StoredAgentTitle>, AgentTitleServiceError> {
        self.store.agent_title(id).await.map_err(Into::into)
    }

    // formal: no decision — Supply the current timestamp for the same Agent and user title.
    pub async fn set_user_title(
        &self,
        id: &AgentId,
        title: &AgentTitle,
    ) -> Result<SetAgentTitleOutcome, AgentTitleServiceError> {
        self.store
            .set_user_agent_title(id, title, now_rfc3339())
            .await
            .map_err(Into::into)
    }

    /// Claim and settle one title after its first durable completed turn.
    // formal: core — Supply the current clock sample to the checked title coordinator. | title_service::rules::title_plan
    pub async fn generate_agent_title(
        &self,
        id: &AgentId,
        context: Option<&AgentTitleGenerationContext>,
        generator: Option<&dyn AgentTitleGenerator>,
    ) -> Result<AgentTitleOutcome, AgentTitleServiceError> {
        self.generate_agent_title_at(id, context, generator, SystemTime::now())
            .await
    }

    #[doc(hidden)]
    // formal: core — Execute the claim and retained-effect route before reading a transcript or calling a generator. | title_service::rules::title_plan
    pub async fn generate_agent_title_at(
        &self,
        id: &AgentId,
        context: Option<&AgentTitleGenerationContext>,
        generator: Option<&dyn AgentTitleGenerator>,
        now: SystemTime,
    ) -> Result<AgentTitleOutcome, AgentTitleServiceError> {
        // A delayed acknowledgement cannot extend the originating capability.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(AGENT_TITLE_CLAIM_SECONDS);
        let request = AgentTitleClaimRequest::new(id.clone(), &self.coordination_holder);
        let Some(claim) = self.store.acquire_agent_title_claim(&request, now).await? else {
            return Ok(AgentTitleOutcome::Skipped);
        };
        let state = self.store.agent_title_effect(id).await?;
        let evidence = match &state {
            AgentTitleEffectState::Legacy => TitleEvidence::Legacy,
            AgentTitleEffectState::Ready => TitleEvidence::Ready,
            AgentTitleEffectState::LegacyUnknown => TitleEvidence::Unknown,
            AgentTitleEffectState::Retained(effect) => {
                TitleEvidence::Retained(effect.result.as_ref())
            }
        };
        let mode = match claim.mode() {
            AgentTitleClaimMode::Generate => TitleMode::Generate,
            AgentTitleClaimMode::FallbackOnly => TitleMode::FallbackOnly,
        };
        match title_plan(mode, evidence, context, generator.as_ref()) {
            TitlePlan::Publish(title) => {
                self.publish(&claim, title, TitlePublication::Generated)
                    .await
            }
            TitlePlan::Refuse => Err(AgentTitleServiceError::EffectUnknown),
            TitlePlan::Fallback { settle } => {
                let transcript = self.transcript(id).await?;
                let fallback = AgentTitle::fallback(Some(transcript.owner_message()));
                let claim = if settle {
                    claim.settle_fallback()
                } else {
                    claim
                };
                self.publish(&claim, &fallback, TitlePublication::Fallback)
                    .await
            }
            TitlePlan::Legacy(context, generator) => {
                let transcript = self.transcript(id).await?;
                self.generate_title(claim, context, *generator, &transcript)
                    .await
            }
            TitlePlan::Custody(context, generator) => {
                let transcript = self.transcript(id).await?;
                self.generate_with_custody(&claim, context, *generator, &transcript, deadline)
                    .await
            }
        }
    }

    // formal: core — Keep the original transcript or refuse missing evidence after the Store read. | title_service::rules::title_transcript
    async fn transcript(
        &self,
        id: &AgentId,
    ) -> Result<AgentTitleTranscript, AgentTitleServiceError> {
        let observed = self.store.agent_title_transcript(id).await?;
        title_transcript(observed).map_err(|()| AgentTitleServiceError::InconsistentEvidence)
    }

    // formal: core — Preserve the single legacy request, budget refusal, retry limit and user-title readback. | title_service::rules::title_retry
    async fn generate_title(
        &self,
        claim: AgentTitleClaim,
        context: &AgentTitleGenerationContext,
        generator: &dyn AgentTitleGenerator,
        transcript: &AgentTitleTranscript,
    ) -> Result<AgentTitleOutcome, AgentTitleServiceError> {
        let fallback = AgentTitle::fallback(Some(transcript.owner_message()));
        let request = AgentTitleGenerationRequest::new(context, transcript);
        let observed = tokio::time::timeout(
            Duration::from_secs(AGENT_TITLE_CALL_TIMEOUT_SECONDS),
            generator.generate(request),
        )
        .await;
        let attempt = match observed {
            Ok(Ok(response)) => TitleAttempt::Received(AgentTitle::sanitize(response.as_str())),
            Ok(Err(error)) => TitleAttempt::Failed {
                budget: error.budget_error(),
                permanent: error.is_permanent(),
            },
            Err(_) => TitleAttempt::TimedOut,
        };
        match title_retry(attempt, claim.attempts()) {
            TitleRetry::Publish(title) => {
                self.publish(&claim, &title, TitlePublication::Generated)
                    .await
            }
            TitleRetry::Budget(reason) => Err(AgentTitleServiceError::Budget(reason)),
            TitleRetry::Settle => {
                self.publish(
                    &claim.settle_fallback(),
                    &fallback,
                    TitlePublication::Fallback,
                )
                .await
            }
            TitleRetry::Readback => {
                let source =
                    self.store
                        .agent_title(claim.agent_id())
                        .await?
                        .map(|title| match title.source {
                            AgentTitleSource::User => TitleOrigin::User,
                            AgentTitleSource::Generated => TitleOrigin::Generated,
                            AgentTitleSource::Fallback => TitleOrigin::Fallback,
                        });
                if title_replaced(source) {
                    Ok(AgentTitleOutcome::Skipped)
                } else {
                    Err(AgentTitleServiceError::GenerationUnavailable)
                }
            }
        }
    }

    // formal: core — Report the exact requested source only after the store acknowledges the fenced write. | title_service::rules::title_completion
    async fn publish(
        &self,
        claim: &AgentTitleClaim,
        title: &AgentTitle,
        publication: TitlePublication,
    ) -> Result<AgentTitleOutcome, AgentTitleServiceError> {
        let source = match publication {
            TitlePublication::Generated => AgentTitleSource::Generated,
            TitlePublication::Fallback => AgentTitleSource::Fallback,
        };
        let completed = self
            .store
            .complete_agent_title(claim, title, source, now_rfc3339())
            .await?;
        Ok(title_completion(publication, completed))
    }
}
