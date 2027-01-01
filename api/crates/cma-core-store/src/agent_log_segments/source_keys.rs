//! Whole-Agent sequence-domain proof, independent of lifetime source length.
use super::{
    corrupt, preview_budget::PreviewBudget, read_observation::ReadPort, Head, TransactionLogError,
};
use crate::agent_log_storage::{malformed_source_key, outside_source_range};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, error::ErrorKind, ClientSession, Collection, Database};
use std::sync::atomic::{AtomicBool, Ordering};

#[doc(hidden)]
#[path = "source_keys_rules.rs"]
pub mod rules;
use rules::{
    source_index_plan, source_index_ready, source_index_refresh, source_outside,
    source_probe_charge, source_range_plan, SourceIndexPlan, SourceProbeCharge, SourceRangePlan,
};

// formal: core — Refuse any pending index before data reads. | Async catalog driver | Inspect within the caller budget, then classify the observed pending count. | agent_log_segments::source_keys::rules::source_index_ready
pub async fn require_index<P: ReadPort>(
    database: &Database,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<(), TransactionLogError> {
    // Catalog qualification is outside the data snapshot, as for the opening index.
    let inspection = P::inspect_source_key_index(database);
    let pending = match budget {
        Some(budget) => budget.catalog(inspection).await?,
        None => inspection.await,
    }
    .map_err(|reason| SandboxStoreError::Unavailable(reason.into()))?;
    if !source_index_ready(pending.len()) {
        return Err(SandboxStoreError::Unavailable(
            "Agent log source-key index migration is required".into(),
        )
        .into());
    }
    Ok(())
}

// formal: core — Retain the acquire/release publication of successful index inspection. | Async catalog driver and atomic flag | Observe the cache and publish only after successful qualification. | agent_log_segments::source_keys::rules::source_index_plan
pub async fn require_index_cached<P: ReadPort>(
    database: &Database,
    cache: &AtomicBool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<(), TransactionLogError> {
    if let SourceIndexPlan::Qualify(cache) =
        source_index_plan(Some((cache, cache.load(Ordering::Acquire))))
    {
        require_index(database, budget).await?;
        cache.store(true, Ordering::Release);
    }
    Ok(())
}

// formal: core — Refuse a source that holds any row outside the captured range. | Async MongoDB driver and atomic flag | Qualify the index, probe the malformed keys on the caller's session, then the outside range. Each of these steps names its own rule. | agent_log_segments::source_keys::rules::source_outside
pub async fn prove<P: ReadPort>(
    database: &Database,
    cache: Option<&AtomicBool>,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<P>>,
    prefetched_outside: Option<bool>,
) -> Result<(), TransactionLogError> {
    let cache_plan = qualify_index(database, cache, budget.as_deref_mut()).await?;
    // Both source queries join the caller's original data snapshot.
    let source = majority_collection::<Document>(database, "agent_log");
    let malformed = malformed_source_key(&source, &head.agent_id, P::SOURCE_KEY_INDEX, snapshot);
    let malformed = match P::measure_segmented_point(malformed.session(&mut *session)).await {
        Ok(row) => row,
        Err(error) => {
            requalify_index(database, cache_plan, &error, budget).await?;
            return Err(TransactionLogError::Driver(error));
        }
    };
    charge_probe(budget.as_deref_mut(), malformed.as_ref())?;
    let found_outside = outside_row::<P>(
        &source,
        head,
        malformed.is_some(),
        prefetched_outside,
        session,
        snapshot,
        budget,
    )
    .await?;
    source_outside(found_outside).map_err(|_| SandboxStoreError::SequenceConflict.into())
}

// formal: core — Qualify the source-key index as its cache allows. | Async catalog driver and atomic flag | Inspect an unknown index, qualify an unconfirmed cache and return the followed plan. | agent_log_segments::source_keys::rules::source_index_plan
async fn qualify_index<'a, P: ReadPort>(
    database: &Database,
    cache: Option<&'a AtomicBool>,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<SourceIndexPlan<&'a AtomicBool>, TransactionLogError> {
    let plan = source_index_plan(cache.map(|cache| (cache, cache.load(Ordering::Acquire))));
    match &plan {
        SourceIndexPlan::Qualify(cache) => require_index_cached(database, cache, budget).await?,
        SourceIndexPlan::Inspect => require_index(database, budget).await?,
        SourceIndexPlan::Qualified(_) => {}
    }
    Ok(plan)
}

// formal: blocked — Tell a command error from every other driver error. | MongoDB driver error | Decided by source_index_refresh from this view. | agent_log_segment_source::only_a_command_error_asks_for_the_index_again
#[doc(hidden)]
pub fn is_command_error(error: &mongodb::error::Error) -> bool {
    matches!(error.kind.as_ref(), ErrorKind::Command(_))
}

// formal: core — Qualify the index again after a command error under a trusted cache. | Async catalog driver and atomic flag | Withdraw the cached confirmation before the new inspection. | agent_log_segments::source_keys::rules::source_index_refresh
async fn requalify_index<P: ReadPort>(
    database: &Database,
    plan: SourceIndexPlan<&AtomicBool>,
    error: &mongodb::error::Error,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<(), TransactionLogError> {
    if let Some(cache) = source_index_refresh(plan, is_command_error(error)) {
        cache.store(false, Ordering::Release);
        require_index(database, budget).await?;
    }
    Ok(())
}

// formal: core — Find out if the source holds a row outside the captured range. | Async MongoDB driver | Report a malformed key as corrupt, reuse a prefetched answer or read and charge one probe. | agent_log_segments::source_keys::rules::source_range_plan
async fn outside_row<P: ReadPort>(
    source: &Collection<Document>,
    head: &Head,
    malformed: bool,
    prefetched: Option<bool>,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<bool, TransactionLogError> {
    match source_range_plan(malformed, prefetched) {
        SourceRangePlan::Malformed => Err(corrupt().into()),
        SourceRangePlan::Prefetched(found) => Ok(found),
        SourceRangePlan::ReadOutside => {
            let outside = outside_source_range(source, &head.agent_id, head.last_seq, snapshot);
            let outside = P::measure_segmented_point(outside.session(session))
                .await
                .map_err(TransactionLogError::Driver)?;
            charge_probe(budget, outside.as_ref())?;
            Ok(outside.is_some())
        }
    }
}

// formal: core — Charge the precise probe observation only when a budget exists. | BSON serialization | Apply the selected document or empty charge. | agent_log_segments::source_keys::rules::source_probe_charge
fn charge_probe<P: ReadPort>(
    budget: Option<&mut PreviewBudget<P>>,
    row: Option<&Document>,
) -> Result<(), TransactionLogError> {
    match budget {
        Some(budget) => match source_probe_charge(row) {
            SourceProbeCharge::Document(row) => budget.charge_document(row),
            SourceProbeCharge::Empty(bytes) => budget.charge(bytes),
        },
        None => Ok(()),
    }
}
