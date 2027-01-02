//! Persist a spend transition only while its policy and accounting evidence are current.

use mongodb::bson::{doc, Document};
use mongodb::error::Error as MongoError;
use mongodb::{ClientSession, Collection};

use crate::allocated_project_rules::projection_matched;
use crate::budget::{BudgetError, PlatformPeriodLedger};
use crate::budget_transition_rules::{
    budget_transition_aborted_error, budget_transition_commit_result,
    budget_transition_counter_fence, budget_transition_effect, budget_transition_next_revision,
    budget_transition_period_write, budget_transition_signed_revision, BudgetTransitionCommit,
    BudgetTransitionCounterFence, BudgetTransitionEffect, BudgetTransitionPeriodWrite,
    BudgetTransitionRevision,
};

pub struct BudgetTransitionSnapshot<'a, C: ?Sized> {
    pub settings: &'a Collection<Document>,
    pub rows: &'a Collection<Document>,
    pub schema_version: i64,
    pub settings_revision: u64,
    pub expected: Option<u64>,
    pub ledger: &'a PlatformPeriodLedger,
    pub counters: Option<&'a C>,
}

pub enum BudgetTransitionWriteError {
    Driver(MongoError),
    Unavailable,
}

// formal: core — Start the original MongoDB transaction and route the actual write result through the commit or guarded abort. | budget_transition_rules::budget_transition_effect
pub async fn persist_budget_transition(
    rows: &Collection<Document>,
    start: impl AsyncFnOnce(&mut ClientSession) -> Result<(), MongoError>,
    write: impl AsyncFnOnce(&mut ClientSession) -> Result<bool, BudgetTransitionWriteError>,
    commit: impl AsyncFnOnce(&mut ClientSession) -> BudgetTransitionCommit,
    abort: impl AsyncFnOnce(&mut ClientSession) -> Result<(), MongoError>,
    retry_flags: impl FnOnce(&MongoError) -> (bool, bool),
) -> Result<bool, BudgetError> {
    let mut session = rows
        .client()
        .start_session()
        .await
        .map_err(|_| BudgetError::Unavailable)?;
    start(&mut session)
        .await
        .map_err(|_| BudgetError::Unavailable)?;

    let error = match budget_transition_effect(write(&mut session).await) {
        BudgetTransitionEffect::Commit => {
            return budget_transition_commit_result(commit(&mut session).await)
                .ok_or(BudgetError::Unavailable);
        }
        BudgetTransitionEffect::AbortStale => None,
        BudgetTransitionEffect::AbortError(error) => Some(error),
    };
    if let Err(error) = abort(&mut session).await {
        tracing::warn!(event = "platform_spend_transition_abort", error = %error,
            "could not confirm closure transition abort");
    }
    match error {
        None => Ok(false),
        Some(BudgetTransitionWriteError::Driver(error)) => {
            let (transient, duplicate) = retry_flags(&error);
            budget_transition_aborted_error(transient, duplicate).ok_or(BudgetError::Unavailable)
        }
        Some(BudgetTransitionWriteError::Unavailable) => Err(BudgetError::Unavailable),
    }
}

// formal: core — Apply the actual MongoDB settings match count to the retained counter snapshot before writing the period. | budget_transition_rules::budget_transition_counter_fence
pub async fn write_budget_transition<C: ?Sized>(
    snapshot: BudgetTransitionSnapshot<'_, C>,
    session: &mut ClientSession,
    fence: impl AsyncFnOnce(
        &Collection<Document>,
        &C,
        &mut ClientSession,
    ) -> Result<bool, BudgetTransitionWriteError>,
    encode: impl FnOnce(PlatformPeriodLedger) -> Result<Document, BudgetError>,
    period_key: impl FnOnce(u64) -> String,
) -> Result<bool, BudgetTransitionWriteError> {
    use BudgetTransitionWriteError::{Driver, Unavailable};

    let settings_revision =
        budget_transition_signed_revision(snapshot.settings_revision).ok_or(Unavailable)?;
    let fenced = snapshot
        .settings
        .update_one(
            doc! {"_id": "platform", "document_schema_version": snapshot.schema_version,
            "revision": settings_revision},
            doc! {"$inc": {"platform_spend_transition_fence": 1_i64}},
        )
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    let counter_match =
        match budget_transition_counter_fence(fenced.matched_count, snapshot.counters) {
            BudgetTransitionCounterFence::Stale => return Ok(false),
            BudgetTransitionCounterFence::Ready => None,
            BudgetTransitionCounterFence::Fence(counters) => {
                Some(fence(snapshot.rows, counters, session).await?)
            }
        };
    let revision = match budget_transition_next_revision(snapshot.ledger.revision, counter_match) {
        BudgetTransitionRevision::Stale => return Ok(false),
        BudgetTransitionRevision::Unavailable => return Err(Unavailable),
        BudgetTransitionRevision::Advance(revision) => revision,
    };
    let mut next = snapshot.ledger.clone();
    next.revision = revision;
    let document = encode(next).map_err(|_| Unavailable)?;
    match budget_transition_period_write(snapshot.expected) {
        BudgetTransitionPeriodWrite::Replace(revision) => {
            let result = snapshot
                .rows
                .replace_one(
                    doc! {"_id": period_key(snapshot.ledger.period_start), "record.revision": revision},
                    document,
                )
                .session(&mut *session)
                .await
                .map_err(Driver)?;
            Ok(projection_matched(result.matched_count))
        }
        BudgetTransitionPeriodWrite::Insert => {
            snapshot
                .rows
                .insert_one(document)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
            Ok(true)
        }
        BudgetTransitionPeriodWrite::Unavailable => Err(Unavailable),
    }
}
