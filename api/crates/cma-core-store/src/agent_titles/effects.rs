//! One retained provider-effect barrier per Agent, independently of claim epochs.

use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::SandboxStoreError, Agent, AgentStatus, AgentTitle, AgentTitleClaim,
        AgentTitleEffect, AgentTitleEffectIntent, AgentTitleEffectState, AgentTitleStoreError,
    },
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    options::{Acknowledgment, ReadConcern, ReadPreference, SelectionCriteria, WriteConcern},
};

use super::{
    claims::{current_agent_filter, rules::title_claim_server_time},
    map_store_error, unavailable,
};
use crate::{
    agent_title_state::{
        effect::{encode, read, CUSTODY, FLOOR},
        lease_filter,
        mutation::rules::Effect,
        read_title_state, TitleState,
    },
    CoreStore,
};

pub mod rules;

use rules::{
    title_accept, title_begin, title_claim_live, title_effect_row, title_request_open,
    title_shown_ready, ClaimedAgent, RetainedRequest, TitleAccept, TitleBegin,
};

type AgentReader = fn(&Document) -> Result<Agent, SandboxStoreError>;

/// The retained title requests of the Agents in one store.
pub struct TitleEffects<'a> {
    pub store: &'a CoreStore,
    /// Whether this store retains every request before it is sent.
    pub custody: bool,
    /// The application's reader of one Agent row.
    pub read_agent: AgentReader,
}

impl TitleEffects<'_> {
    /// Read the effect of an Agent as a sender sees it.
    // formal: core — Show an Agent without a retained effect as ready when this store has custody. | Layer 2 title effect | Read the current row, decode its title state and return any other state unchanged. | agent_titles::effects::rules::title_shown_ready
    pub async fn state(&self, id: &AgentId) -> Result<AgentTitleEffectState, AgentTitleStoreError> {
        let row = self.row(id).await?;
        let agent = (self.read_agent)(&row).map_err(map_store_error)?;
        let state = read_title_state(&row, &agent)?.effect;
        if title_shown_ready(Effect::from(&state), self.custody) {
            return Ok(AgentTitleEffectState::Ready);
        }
        Ok(state)
    }

    /// Retain a request before it is sent and say whether it may be sent.
    // formal: core — Retain the first request of a ready Agent, or confirm the same open request, and permit the send only after the exact row was read again. | MongoDB driver and Layer 2 title effect | An uncertain write is judged by the read that always follows it. | agent_titles::effects::rules::title_begin
    pub async fn begin(
        &self,
        claim: &AgentTitleClaim,
        intent: &AgentTitleEffectIntent,
    ) -> Result<bool, AgentTitleStoreError> {
        checked_intent(claim, intent)?;
        let row = self.row(claim.agent_id()).await?;
        match title_begin(retained_request(&read(&row)?, intent)) {
            TitleBegin::Write => {}
            TitleBegin::Confirm => return self.validate(claim, intent).await,
            TitleBegin::Refuse => return Ok(false),
        }
        let Some(mut filter) = live_filter(&row, claim, self.read_agent)? else {
            return Ok(false);
        };
        filter.insert(CUSTODY, Bson::Null);
        let effect = AgentTitleEffect {
            version: 1,
            intent: intent.clone(),
            result: None,
        };
        let result = self
            .store
            .agents()
            .update_one(
                filter,
                doc! {"$set": {FLOOR: 2_i32, CUSTODY: encode(&effect)?}},
            )
            .write_concern(majority())
            .await;
        if result.is_err() {
            tracing::warn!(effect = %intent.nonce,
                "title effect intent acknowledgement uncertain; checking exact retained identity"
            );
        }
        // Readback is mandatory even on success. Only the caller retaining the
        // original capability may consume it after this exact/live confirmation.
        let confirmed = self.validate(claim, intent).await?;
        if confirmed {
            tracing::info!(effect = %intent.nonce, "automatic title provider effect intent confirmed");
        }
        Ok(confirmed)
    }

    /// Whether the retained request may still be sent under its claim.
    // formal: core — Require the retained request without an answer, its live claim and an unchanged row before the end of the claim. | MongoDB driver and Layer 2 title effect | The primary answers the last read with the exact stored effect and its own time. | agent_titles::effects::rules::title_request_open
    pub async fn validate(
        &self,
        claim: &AgentTitleClaim,
        intent: &AgentTitleEffectIntent,
    ) -> Result<bool, AgentTitleStoreError> {
        intent.validate()?;
        let row = self.row(claim.agent_id()).await?;
        let state = read(&row)?;
        let request = retained_request(&state, intent);
        let effect = match state {
            AgentTitleEffectState::Retained(effect)
                if title_request_open(request, intent.matches_claim(claim)) =>
            {
                effect
            }
            _ => return Ok(false),
        };
        let Some(mut filter) = live_filter(&row, claim, self.read_agent)? else {
            return Ok(false);
        };
        filter.insert(CUSTODY, encode(&effect)?);
        Ok(self
            .store
            .agents()
            .find_one(filter)
            .read_concern(ReadConcern::linearizable())
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(unavailable)?
            .is_some())
    }

    /// Retain the answer to a request and say whether exactly this answer is stored.
    // formal: core — Write the first answer to the retained request under its live claim, or compare a repeated one. | MongoDB driver and Layer 2 title effect | An uncertain write is judged by the read that always follows it. | agent_titles::effects::rules::title_accept
    pub async fn accept(
        &self,
        claim: &AgentTitleClaim,
        intent: &AgentTitleEffectIntent,
        title: &AgentTitle,
    ) -> Result<bool, AgentTitleStoreError> {
        checked_intent(claim, intent)?;
        let row = self.row(claim.agent_id()).await?;
        let state = read(&row)?;
        let same_answer = state.accepted() == Some(title);
        let accept = title_accept(retained_request(&state, intent), same_answer);
        let mut effect = match (accept, state) {
            (TitleAccept::Write, AgentTitleEffectState::Retained(effect)) => effect,
            (TitleAccept::Settled(accepted), _) => return Ok(accepted),
            (TitleAccept::Write, _) => return Ok(false),
        };
        let Some(mut filter) = live_filter(&row, claim, self.read_agent)? else {
            return Ok(false);
        };
        filter.insert(CUSTODY, encode(&effect)?);
        effect.result = Some(title.clone());
        let result = self
            .store
            .agents()
            .update_one(filter, doc! {"$set": {CUSTODY: encode(&effect)?}})
            .write_concern(majority())
            .await;
        if result.is_err() {
            tracing::warn!(effect = %intent.nonce,
                "title effect result acknowledgement uncertain; checking exact retained identity"
            );
        }
        let stored = read(&self.row(claim.agent_id()).await?)?;
        let exact = retained_exactly(&stored, &effect);
        if exact {
            tracing::debug!(effect = %intent.nonce, "title effect result retained; publication may proceed without redispatch");
        }
        Ok(exact)
    }

    // formal: core — Read the current Agent row from the primary; a missing row is NotFound. | MongoDB driver | Read linearizably with a time limit and pass the optional row. | agent_titles::effects::rules::title_effect_row
    async fn row(&self, id: &AgentId) -> Result<Document, AgentTitleStoreError> {
        // A write-concern error can precede the majority commit point. A fresh
        // majority read may still return the pre-write row. The unique _id barrier
        // waits for current primary state; absence never authorizes redispatch.
        let row = self
            .store
            .agents()
            .find_one(doc! {"_id": id.as_str()})
            .read_concern(ReadConcern::linearizable())
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .max_time(std::time::Duration::from_secs(2))
            .await
            .map_err(unavailable)?;
        title_effect_row(row).map_err(AgentTitleStoreError::from)
    }
}

/// Refuse a request that is not valid or belongs to another claim.
// formal: blocked — Refuse a request that Layer 2 does not accept and one of another claim, in this order. | Layer 2 title intent and claim | The verifier does not see them; the test gives a corrupt request, a foreign claim and the exact one. | title_effects::a_request_belongs_to_its_claim
pub fn checked_intent(
    claim: &AgentTitleClaim,
    intent: &AgentTitleEffectIntent,
) -> Result<(), AgentTitleStoreError> {
    intent.validate()?;
    if !intent.matches_claim(claim) {
        return Err(AgentTitleStoreError::InvalidClaim);
    }
    Ok(())
}

/// Name what an Agent row retains about one request.
// formal: blocked — Name each title effect and compare the retained request with the given one. | Layer 2 title effect | The verifier does not see the state; the test names every state with the same and another request. | title_effects::every_effect_state_names_its_request
pub fn retained_request(
    state: &AgentTitleEffectState,
    intent: &AgentTitleEffectIntent,
) -> RetainedRequest {
    match state {
        AgentTitleEffectState::Legacy | AgentTitleEffectState::LegacyUnknown => {
            RetainedRequest::Unknown
        }
        AgentTitleEffectState::Ready => RetainedRequest::Ready,
        AgentTitleEffectState::Retained(effect) => RetainedRequest::Retained {
            same: effect.intent == *intent,
            answered: effect.result.is_some(),
        },
    }
}

/// Whether the row retains exactly this effect.
// formal: blocked — Compare the retained effect in every field. | Layer 2 title effect | The verifier does not see the effect; the test changes the request, the answer and the state. | title_effects::only_the_exact_effect_is_retained
pub fn retained_exactly(stored: &AgentTitleEffectState, effect: &AgentTitleEffect) -> bool {
    matches!(stored, AgentTitleEffectState::Retained(stored) if **stored == *effect)
}

/// Match the unchanged Agent row while the claim is live, or give nothing when it is not.
// formal: core — Match the unchanged Agent, title, floor and lease until the end of the claim. | Layer 2 Agent and claim, BSON document | Decode the row, pass its identity, status, source and lease and compare the end of the claim with the time of the database; a row without a floor is corrupt. | agent_titles::effects::rules::title_claim_live
pub fn live_filter(
    row: &Document,
    claim: &AgentTitleClaim,
    read_agent: AgentReader,
) -> Result<Option<Document>, AgentTitleStoreError> {
    let agent = read_agent(row).map_err(map_store_error)?;
    let state = read_title_state(row, &agent)?;
    if !title_claim_live(ClaimedAgent {
        same_agent: agent.id == *claim.agent_id(),
        deleted: agent.status == AgentStatus::Deleted,
        stored: state.stored.as_ref().map(|title| title.source.into()),
        leased: state
            .lease
            .as_ref()
            .is_some_and(|lease| lease.matches_claim(claim)),
    }) {
        return Ok(None);
    }
    let mut filter = current_agent_filter(&agent);
    filter.extend(lease_filter(claim, state.stored.is_some()));
    filter.insert(
        FLOOR,
        row.get(FLOOR)
            .cloned()
            .ok_or(AgentTitleStoreError::Corrupt)?,
    );
    filter.insert("title", row.get("title").cloned().unwrap_or(Bson::Null));
    // Server time gates both the original dispatch and a new result mutation.
    filter.insert("$expr", before_end(claim));
    Ok(Some(filter))
}

/// Preserve any existing predicate while adding custody's server-time fence.
// formal: core — Fence a publication by the database clock when the Agent retains effects. | BSON document | Join the unchanged predicate with the end of the claim. | agent_titles::claims::rules::title_claim_server_time
pub fn publication_filter(filter: &mut Document, claim: &AgentTitleClaim, state: &TitleState) {
    if title_claim_server_time(false, Effect::from(&state.effect)) {
        let existing = std::mem::take(filter);
        *filter = doc! {"$and": [existing, {"$expr": before_end(claim)}]};
    }
}

// formal: no decision — Compare the time of the database with the end of the claim.
fn before_end(claim: &AgentTitleClaim) -> Document {
    doc! {"$lt": ["$$NOW", DateTime::from_system_time(claim.expires_at())]}
}

// formal: no decision — Construct the majority write concern.
fn majority() -> WriteConcern {
    WriteConcern::builder().w(Acknowledgment::Majority).build()
}
