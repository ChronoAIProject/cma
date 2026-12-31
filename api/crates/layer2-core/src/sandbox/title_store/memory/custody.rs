use super::*;

impl InMemoryAgentTitleStore {
    pub(super) fn validate_effect(
        &self,
        claim: &AgentTitleClaim,
        intent: &AgentTitleEffectIntent,
    ) -> Result<bool, AgentTitleStoreError> {
        intent.validate()?;
        let state = self.lock();
        let agent = state
            .agents
            .get(claim.agent_id())
            .ok_or(AgentTitleStoreError::NotFound)?;
        Ok(live(agent, claim, intent)
            && agent.effect.hold() == TitleEffectHold::Unresolved
            && same_intent(agent, intent))
    }
    pub(super) fn mutate_effect(
        &self,
        claim: &AgentTitleClaim,
        intent: &AgentTitleEffectIntent,
        title: Option<&AgentTitle>,
    ) -> Result<bool, AgentTitleStoreError> {
        intent.validate()?;
        let mut state = self.lock();
        let agent = state
            .agents
            .get_mut(claim.agent_id())
            .ok_or(AgentTitleStoreError::NotFound)?;
        match title_effect_write(
            agent.effect.hold(),
            same_intent(agent, intent),
            title.is_some(),
            agent.effect.accepted() == title,
            live(agent, claim, intent),
        ) {
            TitleEffectWrite::Refuse => Ok(false),
            TitleEffectWrite::Replay => Ok(true),
            TitleEffectWrite::Retain => {
                agent.effect = AgentTitleEffectState::Retained(Box::new(AgentTitleEffect {
                    version: 1,
                    intent: intent.clone(),
                    result: title.cloned(),
                }));
                Ok(true)
            }
        }
    }
}

fn same_intent(agent: &MemoryAgent, intent: &AgentTitleEffectIntent) -> bool {
    matches!(&agent.effect, AgentTitleEffectState::Retained(effect) if &effect.intent == intent)
}

fn live(agent: &MemoryAgent, claim: &AgentTitleClaim, intent: &AgentTitleEffectIntent) -> bool {
    title_effect_live(
        intent.matches_claim(claim),
        agent.work.lease.as_ref() == Some(claim),
        claim.expires_at() <= SystemTime::now(),
        held_title(agent.title.as_ref()),
    )
}
