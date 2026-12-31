use super::*;
use layer2_core::sandbox::AgentTitleEffectIntent;
use rules::{title_preparation, title_step, TitlePrepared, TitleStage, TitleStep};
use tokio::time::{timeout_at, Instant};

impl AgentTitleService {
    // formal: core — Keep preparation before intent and enforce both store fences before the single dispatch. | title_service::rules::title_preparation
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
        let preparation = match prepared {
            Ok(capability) => Ok(capability),
            Err(error) => Err(error.budget_error()),
        };
        let prepared = match title_preparation(preparation) {
            TitlePrepared::Ready(capability) => capability,
            TitlePrepared::Budget(reason) => return Err(AgentTitleServiceError::Budget(reason)),
            TitlePrepared::Unavailable => {
                return Err(AgentTitleServiceError::GenerationUnavailable)
            }
        };
        let intent = AgentTitleEffectIntent::new(claim, transcript, prepared.as_ref())?;
        // From this point any error/cancellation may leave a committed intent.
        // Only this stack owns the original never-consumed capability.
        let begun = timeout_at(
            deadline,
            self.store.begin_agent_title_effect(claim, &intent),
        )
        .await
        .map_err(|_| AgentTitleServiceError::EffectUnknown)??;
        if title_step(TitleStage::Begin, begun) != TitleStep::Validate {
            return Err(AgentTitleServiceError::EffectUnknown);
        }
        let validated = timeout_at(
            deadline,
            self.store.validate_agent_title_effect(claim, &intent),
        )
        .await
        .map_err(|_| AgentTitleServiceError::EffectUnknown)??;
        if title_step(TitleStage::Validate, validated) != TitleStep::Dispatch {
            return Err(AgentTitleServiceError::EffectUnknown);
        }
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
        if title_step(TitleStage::Accept, accepted) != TitleStep::Publish {
            return Err(AgentTitleServiceError::EffectUnknown);
        }
        self.publish(claim, &title, TitlePublication::Generated)
            .await
    }
}
