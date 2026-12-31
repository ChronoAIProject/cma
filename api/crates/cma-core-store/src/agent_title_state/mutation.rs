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

pub type TitleMutation =
    rules::TitleMutationData<AgentId, AgentTitle, AgentTitleClaim, AgentTitleSource>;

impl rules::TitleMutationData<AgentId, AgentTitle, AgentTitleClaim, AgentTitleSource> {
    // formal: core — Project decoded title state and invoke the settlement decision. | AgentTitle, BSON DateTime | Borrow the stored source, the retained effect, the completion and the lease. | agent_title_state::mutation::rules::settlement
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

    // formal: core — Name the Agent of the claim or of the user request. | Layer 2 title types | Take the ID that the selected view borrows. | agent_title_state::mutation::rules::title_mutation_view
    pub fn id(&self) -> &AgentId {
        match rules::title_mutation_view(self) {
            rules::TitleMutationView::Automatic { claim, .. } => claim.agent_id(),
            rules::TitleMutationView::User { id, .. } => id,
        }
    }

    // formal: core — Give the title of the change. | Layer 2 title types | Take the title that the selected view borrows. | agent_title_state::mutation::rules::title_mutation_view
    pub fn title(&self) -> &AgentTitle {
        match rules::title_mutation_view(self) {
            rules::TitleMutationView::Automatic { title, .. }
            | rules::TitleMutationView::User { title, .. } => title,
        }
    }

    // formal: core — Give an automatic title its own source and a user title the user source. | Layer 2 title types | Pass the change and the user source. | agent_title_state::mutation::rules::title_mutation_source
    pub fn source(&self) -> AgentTitleSource {
        *rules::title_mutation_source(self, &AgentTitleSource::User)
    }

    // formal: core — Give the time of the change. | Layer 2 title types | Take the time that the selected view borrows. | agent_title_state::mutation::rules::title_mutation_view
    pub fn set_at(&self) -> &str {
        match rules::title_mutation_view(self) {
            rules::TitleMutationView::Automatic { set_at, .. }
            | rules::TitleMutationView::User { set_at, .. } => set_at,
        }
    }

    // formal: core — Write the completion of an automatic claim or of a user operation. | BSON document | Pass the values of the selected view to its writer. | agent_title_state::mutation::rules::title_mutation_view
    pub fn completion_fields(&self) -> Document {
        match rules::title_mutation_view(self) {
            rules::TitleMutationView::Automatic {
                claim,
                title,
                source,
                set_at,
            } => automatic_completion_fields(claim, title, *source, set_at),
            rules::TitleMutationView::User {
                title,
                set_at,
                operation_token,
                ..
            } => user_completion_fields(title, set_at, operation_token),
        }
    }

    // formal: core — Prove an automatic change by its claim and a user change by its token. | Layer 2 title types | Copy the value of the selected view. | agent_title_state::mutation::rules::title_mutation_view
    pub fn proof(&self) -> CompletionProof {
        match rules::title_mutation_view(self) {
            rules::TitleMutationView::Automatic { claim, .. } => {
                CompletionProof::Automatic(claim.clone())
            }
            rules::TitleMutationView::User {
                operation_token, ..
            } => CompletionProof::User(operation_token.to_owned()),
        }
    }

    // formal: core — Report an automatic change as completed and a user change as set. | Layer 2 title types | Name the selected result with the public type. | agent_title_state::mutation::rules::title_mutation_success
    pub fn success_outcome(&self) -> TitleOutcome {
        match rules::title_mutation_success(self) {
            rules::TitlePublished::Automatic { completed } => TitleOutcome::Automatic(completed),
            rules::TitlePublished::UserSet => TitleOutcome::User(SetAgentTitleOutcome::Set),
        }
    }
}

impl From<AgentTitleSource> for rules::Source {
    // formal: core — Give a title source the rule value of its stored name. | Layer 2 title types | Pass the stored name that Layer 2 gives the source. | agent_title_state::mutation::rules::title_source_named
    fn from(source: AgentTitleSource) -> Self {
        rules::title_source_named(source.as_str())
    }
}

impl From<AgentTitleClaimMode> for rules::ClaimMode {
    // formal: core — Give a claim mode the rule value of its stored name. | Layer 2 title types | Name the variant with its stored name. | agent_title_state::mutation::rules::title_claim_mode_named
    fn from(mode: AgentTitleClaimMode) -> Self {
        rules::title_claim_mode_named(match mode {
            AgentTitleClaimMode::Generate => "generate",
            AgentTitleClaimMode::FallbackOnly => "fallback_only",
        })
    }
}
