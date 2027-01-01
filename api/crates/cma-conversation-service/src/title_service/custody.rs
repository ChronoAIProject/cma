use super::*;
use layer2_core::sandbox::{AgentTitleEffectIntent, AgentTitleGenerationError, PreparedAgentTitle};
use rules::{title_preparation, title_step, TitlePrepared, TitleStage, TitleStep};
use tokio::time::{timeout_at, Instant};

impl AgentTitleService {
    // formal: core — Keep preparation before intent and enforce both store fences before the single dispatch. | title_service::rules::title_step
    pub(super) async fn generate_with_custody(
        &self,
        claim: &AgentTitleClaim,
        context: &AgentTitleGenerationContext,
        generator: &dyn AgentTitleGenerator,
        transcript: &AgentTitleTranscript,
        deadline: Instant,
    ) -> Result<AgentTitleOutcome, AgentTitleServiceError> {
        let prepared = timeout_at(
            deadline,
            generator.prepare(AgentTitleGenerationRequest::new(context, transcript)),
        )
        .await
        .map_err(|_| AgentTitleServiceError::GenerationUnavailable)?;
        let prepared = accept_preparation(prepared)?;
        let intent = AgentTitleEffectIntent::new(claim, transcript, prepared.as_ref())?;
        // From this point any error/cancellation may leave a committed intent.
        // Only this stack owns the original never-consumed capability.
        let begun = timeout_at(
            deadline,
            self.store.begin_agent_title_effect(claim, &intent),
        )
        .await
        .map_err(|_| AgentTitleServiceError::EffectUnknown)??;
        let TitleStep::Validate = title_step(TitleStage::Begin, begun) else {
            return Err(AgentTitleServiceError::EffectUnknown);
        };
        let validated = timeout_at(
            deadline,
            self.store.validate_agent_title_effect(claim, &intent),
        )
        .await
        .map_err(|_| AgentTitleServiceError::EffectUnknown)??;
        let TitleStep::Dispatch = title_step(TitleStage::Validate, validated) else {
            return Err(AgentTitleServiceError::EffectUnknown);
        };
        let response = timeout_at(deadline, prepared.dispatch())
            .await
            .map_err(|_| AgentTitleServiceError::EffectUnknown)?
            .map_err(|_| AgentTitleServiceError::EffectUnknown)?;
        let title =
            AgentTitle::sanitize(response.as_str()).ok_or(AgentTitleServiceError::EffectUnknown)?;
        let accepted = self
            .store
            .accept_agent_title_effect(claim, &intent, &title)
            .await?;
        let TitleStep::Publish = title_step(TitleStage::Accept, accepted) else {
            return Err(AgentTitleServiceError::EffectUnknown);
        };
        self.publish(claim, &title, TitlePublication::Generated)
            .await
    }
}

// formal: core — Preserve the original prepared capability or return the exact classified refusal. | title_service::rules::title_preparation
fn accept_preparation(
    prepared: Result<Box<dyn PreparedAgentTitle>, AgentTitleGenerationError>,
) -> Result<Box<dyn PreparedAgentTitle>, AgentTitleServiceError> {
    let preparation = match prepared {
        Ok(capability) => Ok(capability),
        Err(error) => Err(error.budget_error()),
    };
    match title_preparation(preparation) {
        TitlePrepared::Ready(capability) => Ok(capability),
        TitlePrepared::Budget(reason) => Err(AgentTitleServiceError::Budget(reason)),
        TitlePrepared::Unavailable => Err(AgentTitleServiceError::GenerationUnavailable),
    }
}
