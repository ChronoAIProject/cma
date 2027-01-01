//! Claim a waiting suggestion before the model runs.

use layer2_core::sandbox::{
    suggestions::{SuggestionWork, STRATEGY_VERSION},
    AgentReadError,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    attempts::{driver_end, end_attempt, AttemptEnd},
    context::{ContextError, SuggestionSource},
    decode, document,
    rules::{
        claim_owners, claim_selection, claimable, suggestion_next, ClaimOwners, SuggestionNext,
    },
    unavailable,
};
use crate::{sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS, CoreStore};

// formal: core — Encode the claimable states and the admitted owners. Without an admitted owner nothing is read. | suggestions::rules::claim_owners
pub fn claim_filter(owners: Option<&[&str]>, now_ms: u64) -> Option<Document> {
    let due = claimable(STRATEGY_VERSION, now_ms);
    let mut filter = doc! {"version": due.strategy, "$or": [
        {"status": due.waiting}, {"status": due.held, "deadline_ms": {"$lte": due.ended_by}}
    ]};
    match claim_owners(owners.map(<[&str]>::len)) {
        ClaimOwners::Nobody => return None,
        ClaimOwners::Everyone => {}
        ClaimOwners::Listed => {
            filter.insert("owner", doc! {"$in": owners.unwrap_or_default()});
        }
    }
    Some(filter)
}

impl CoreStore {
    /// Claim the oldest suggestion that the filter selects, and return it only when the model may run.
    // formal: core — Repeat only an aborted transaction. An uncertain claim never runs the model and never claims another suggestion. | suggestions::rules::suggestion_next
    pub async fn claim_suggestion(
        &self,
        source: &impl SuggestionSource,
        filter: &Document,
        now_ms: u64,
    ) -> Result<Option<SuggestionWork>, AgentReadError> {
        let mut selected = None;
        for _ in 0..TRANSACTION_ATTEMPTS {
            let attempt = self.claim_attempt(source, filter, now_ms, &mut selected);
            match suggestion_next(attempt.await) {
                SuggestionNext::Answer(claimed) => return Ok(claimed.flatten()),
                SuggestionNext::Refuse(error) => return Err(error),
                SuggestionNext::Unavailable(error) => return Err(unavailable(error)),
                SuggestionNext::Again => {}
            }
        }
        Err(unavailable("suggestion claim retry budget exhausted"))
    }

    // formal: no decision — Run one claim in its own transaction.
    async fn claim_attempt(
        &self,
        source: &impl SuggestionSource,
        filter: &Document,
        now_ms: u64,
        selected: &mut Option<String>,
    ) -> AttemptEnd<Option<SuggestionWork>> {
        let mut session = match self.suggestion_session().await {
            Ok(session) => session,
            Err(error) => return driver_end(error),
        };
        let claimed = self
            .write_claim(source, filter, now_ms, selected, &mut session)
            .await;
        end_attempt(&mut session, claimed).await
    }

    /// Record the step of the selected suggestion. The inner value is the suggestion that the model may answer.
    // formal: core — Stay with the first selected suggestion and store the step that the domain rule gives it. | MongoDB driver and Layer 2 suggestion | The step is decided by cma_sandbox_domain::suggestion::suggestion_claim. | suggestions::rules::claim_selection
    async fn write_claim(
        &self,
        source: &impl SuggestionSource,
        filter: &Document,
        now_ms: u64,
        selected: &mut Option<String>,
        session: &mut ClientSession,
    ) -> Result<Option<Option<SuggestionWork>>, ContextError> {
        let rows = self.suggestion_rows();
        let mut filter = filter.clone();
        if let Some(id) = selected.as_ref() {
            filter.insert("_id", id);
        }
        let Some(row) = rows
            .find_one(filter)
            .sort(doc! {"created_at_ms": 1, "_id": 1})
            .session(&mut *session)
            .await
            .map_err(ContextError::Driver)?
        else {
            return Ok(None);
        };
        let mut work = decode(&row).map_err(ContextError::Domain)?;
        *selected = Some(claim_selection(selected.take(), work.id.clone()));
        let lineage = self
            .current_suggestion_lineage(source, &work, session, false)
            .await?;
        let generate = work.claim(lineage.is_some(), now_ms);
        rows.replace_one(
            doc! {"_id": &work.id},
            document(&work).map_err(ContextError::Domain)?,
        )
        .session(session)
        .await
        .map_err(ContextError::Driver)?;
        Ok(Some(generate.then_some(work)))
    }
}
