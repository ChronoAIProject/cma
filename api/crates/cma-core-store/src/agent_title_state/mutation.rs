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

pub type TitleOutcome = rules::TitleOutcomeData<SetAgentTitleOutcome>;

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
        use rules::{Effect, Mutation, Source};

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
            } => Mutation::Automatic {
                effect: Effect::from(&state.effect),
                proposed: title.as_str(),
                source: Source::from(*source),
                requested: claim_identity(claim),
                completion: state.completed_claim.as_ref().map(StoredClaim::identity),
                lease: state.lease.as_ref().map(StoredClaim::identity),
            },
            Self::User { .. } => Mutation::User,
        };
        rules::title_settlement_outcome(
            rules::settlement(existing, mutation),
            SetAgentTitleOutcome::AlreadySet,
        )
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

    // formal: core — Report an automatic change as completed and a user change as set. | Layer 2 title types | Pass the change and the answer for a set title. | agent_title_state::mutation::rules::title_mutation_success
    pub fn success_outcome(&self) -> TitleOutcome {
        rules::title_mutation_success(self, SetAgentTitleOutcome::Set)
    }
}

// Layer 2 declares these enums, so the verifier cannot see them. Each function below renames
// their variants one by one and decides nothing else.
impl From<AgentTitleSource> for rules::Source {
    // formal: blocked — Give each title source its rule value. | Layer 2 title types | The verifier does not see the source; the test names all three. | title_mutation::title_sources_and_claim_modes_keep_their_meaning
    fn from(source: AgentTitleSource) -> Self {
        match source {
            AgentTitleSource::Fallback => Self::Fallback,
            AgentTitleSource::Generated => Self::Generated,
            AgentTitleSource::User => Self::User,
        }
    }
}

impl From<rules::Source> for AgentTitleSource {
    // formal: blocked — Give each source of a rule its public value. | Layer 2 title types | The verifier does not see the source; the test names all three. | title_mutation::title_sources_and_claim_modes_keep_their_meaning
    fn from(source: rules::Source) -> Self {
        match source {
            rules::Source::Fallback => Self::Fallback,
            rules::Source::Generated => Self::Generated,
            rules::Source::User => Self::User,
        }
    }
}

impl From<AgentTitleClaimMode> for rules::ClaimMode {
    // formal: blocked — Give each claim mode its rule value. | Layer 2 title types | The verifier does not see the mode; the test names both. | title_mutation::title_sources_and_claim_modes_keep_their_meaning
    fn from(mode: AgentTitleClaimMode) -> Self {
        match mode {
            AgentTitleClaimMode::Generate => Self::Generate,
            AgentTitleClaimMode::FallbackOnly => Self::FallbackOnly,
        }
    }
}

impl From<rules::ClaimMode> for AgentTitleClaimMode {
    // formal: blocked — Give each claim mode of a rule its public value. | Layer 2 title types | The verifier does not see the mode; the test names both. | title_mutation::title_sources_and_claim_modes_keep_their_meaning
    fn from(mode: rules::ClaimMode) -> Self {
        match mode {
            rules::ClaimMode::Generate => Self::Generate,
            rules::ClaimMode::FallbackOnly => Self::FallbackOnly,
        }
    }
}

impl<'a> From<&'a AgentTitleEffectState> for rules::Effect<'a> {
    // formal: blocked — Give each effect state its rule value; without a retained result the effect is unresolved. | Layer 2 title effect | The verifier does not see the state; the test names all four and both results. | title_mutation::every_effect_state_keeps_its_meaning
    fn from(state: &'a AgentTitleEffectState) -> Self {
        match state {
            AgentTitleEffectState::Legacy => Self::Legacy,
            AgentTitleEffectState::Ready => Self::Ready,
            AgentTitleEffectState::LegacyUnknown => Self::Unresolved,
            AgentTitleEffectState::Retained(effect) => match effect.result.as_ref() {
                Some(accepted) => Self::Accepted(accepted.as_str()),
                None => Self::Unresolved,
            },
        }
    }
}
