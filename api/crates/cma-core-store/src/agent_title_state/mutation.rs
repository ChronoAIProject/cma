use layer2_core::ids::AgentId;
use layer2_core::sandbox::{
    AgentTitle, AgentTitleClaim, AgentTitleClaimMode, AgentTitleEffectState, AgentTitleSource,
    SetAgentTitleOutcome,
};
use mongodb::bson::Document;

use super::{
    automatic_completion_fields, claim_identity, user_completion_fields, StoredClaim, TitleState,
};

pub mod rules;

#[derive(Clone, Copy)]
pub enum TitleOutcome {
    Automatic(bool),
    User(SetAgentTitleOutcome),
}

#[derive(Clone)]
pub enum CompletionProof {
    Automatic(AgentTitleClaim),
    User(String),
}

pub enum TitleMutation {
    Automatic {
        claim: AgentTitleClaim,
        title: AgentTitle,
        source: AgentTitleSource,
        set_at: String,
    },
    User {
        id: AgentId,
        title: AgentTitle,
        set_at: String,
        operation_token: String,
    },
}

impl TitleMutation {
    // formal: core — Project decoded title state and invoke the settlement decision. | AgentTitle, BSON DateTime | agent_title_state::mutation::rules::settlement
    pub fn settled(&self, state: &TitleState) -> Option<TitleOutcome> {
        use rules::{Effect, Mutation, Settlement, Source};

        let existing = state
            .stored
            .as_ref()
            .map(|stored| Source::from(stored.source));
        let mutation = match self {
            Self::Automatic {
                claim,
                title,
                source,
                ..
            } => {
                let effect = match &state.effect {
                    AgentTitleEffectState::Legacy => Effect::Legacy,
                    AgentTitleEffectState::Ready => Effect::Ready,
                    AgentTitleEffectState::LegacyUnknown => Effect::Unresolved,
                    AgentTitleEffectState::Retained(effect) => match effect.result.as_ref() {
                        Some(accepted) => Effect::Accepted(accepted.as_str()),
                        None => Effect::Unresolved,
                    },
                };
                Mutation::Automatic {
                    effect,
                    proposed: title.as_str(),
                    source: Source::from(*source),
                    requested: claim_identity(claim),
                    completion: state.completed_claim.as_ref().map(StoredClaim::identity),
                    lease: state.lease.as_ref().map(StoredClaim::identity),
                }
            }
            Self::User { .. } => Mutation::User,
        };
        match rules::settlement(existing, mutation) {
            Settlement::Proceed => None,
            Settlement::Automatic(completed) => Some(TitleOutcome::Automatic(completed)),
            Settlement::AlreadySet => Some(TitleOutcome::User(SetAgentTitleOutcome::AlreadySet)),
        }
    }

    pub fn id(&self) -> &AgentId {
        match self {
            Self::Automatic { claim, .. } => claim.agent_id(),
            Self::User { id, .. } => id,
        }
    }

    pub fn title(&self) -> &AgentTitle {
        match self {
            Self::Automatic { title, .. } | Self::User { title, .. } => title,
        }
    }

    pub fn source(&self) -> AgentTitleSource {
        match self {
            Self::Automatic { source, .. } => *source,
            Self::User { .. } => AgentTitleSource::User,
        }
    }

    pub fn set_at(&self) -> &str {
        match self {
            Self::Automatic { set_at, .. } | Self::User { set_at, .. } => set_at,
        }
    }

    pub fn completion_fields(&self) -> Document {
        match self {
            Self::Automatic {
                claim,
                title,
                source,
                set_at,
            } => automatic_completion_fields(claim, title, *source, set_at),
            Self::User {
                title,
                set_at,
                operation_token,
                ..
            } => user_completion_fields(title, set_at, operation_token),
        }
    }

    pub fn proof(&self) -> CompletionProof {
        match self {
            Self::Automatic { claim, .. } => CompletionProof::Automatic(claim.clone()),
            Self::User {
                operation_token, ..
            } => CompletionProof::User(operation_token.clone()),
        }
    }

    pub fn success_outcome(&self) -> TitleOutcome {
        match self {
            Self::Automatic { .. } => TitleOutcome::Automatic(true),
            Self::User { .. } => TitleOutcome::User(SetAgentTitleOutcome::Set),
        }
    }
}

impl From<AgentTitleSource> for rules::Source {
    fn from(source: AgentTitleSource) -> Self {
        match source {
            AgentTitleSource::Fallback => Self::Fallback,
            AgentTitleSource::Generated => Self::Generated,
            AgentTitleSource::User => Self::User,
        }
    }
}

impl From<AgentTitleClaimMode> for rules::ClaimMode {
    fn from(mode: AgentTitleClaimMode) -> Self {
        match mode {
            AgentTitleClaimMode::Generate => Self::Generate,
            AgentTitleClaimMode::FallbackOnly => Self::FallbackOnly,
        }
    }
}
