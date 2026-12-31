//! Whole-Agent sequence-domain proof, independent of lifetime source length.
use super::{
    corrupt, preview_budget::PreviewBudget, read_observation::ReadPort, Head, TransactionLogError,
};
use crate::agent_log_storage::{malformed_source_key, outside_source_range};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, error::ErrorKind, ClientSession, Database};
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

// formal: core — Preserve cache qualification, error precedence and exact source-row absence. | Async MongoDB driver and atomic flag | Use the original session and budget for each probe and execute its selected route. | rules::source_index_plan, rules::source_index_refresh, rules::source_probe_charge, rules::source_range_plan, rules::source_outside
pub async fn prove<P: ReadPort>(
    database: &Database,
    cache: Option<&AtomicBool>,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<P>>,
    prefetched_outside: Option<bool>,
) -> Result<(), TransactionLogError> {
    let cache_plan = source_index_plan(cache.map(|cache| (cache, cache.load(Ordering::Acquire))));
    match &cache_plan {
        SourceIndexPlan::Qualify(cache) => {
            require_index_cached(database, cache, budget.as_deref_mut()).await?;
        }
        SourceIndexPlan::Inspect => {
            require_index(database, budget.as_deref_mut()).await?;
        }
        SourceIndexPlan::Qualified(_) => {}
    }
    // Both source queries join the caller's original data snapshot.
    let source = majority_collection::<Document>(database, "agent_log");
    let malformed = malformed_source_key(&source, &head.agent_id, P::SOURCE_KEY_INDEX, snapshot);
    let malformed = match P::measure_segmented_point(malformed.session(&mut *session)).await {
        Ok(row) => row,
        Err(error) => {
            if let Some(cache) = source_index_refresh(
                cache_plan,
                matches!(error.kind.as_ref(), ErrorKind::Command(_)),
            ) {
                cache.store(false, Ordering::Release);
                require_index(database, budget.as_deref_mut()).await?;
            }
            return Err(TransactionLogError::Driver(error));
        }
    };
    charge_probe(budget.as_deref_mut(), malformed.as_ref())?;
    let found_outside = match source_range_plan(malformed.is_some(), prefetched_outside) {
        SourceRangePlan::Malformed => return Err(corrupt().into()),
        SourceRangePlan::Prefetched(found) => found,
        SourceRangePlan::ReadOutside => {
            let outside = outside_source_range(&source, &head.agent_id, head.last_seq, snapshot);
            let outside = P::measure_segmented_point(outside.session(session))
                .await
                .map_err(TransactionLogError::Driver)?;
            charge_probe(budget, outside.as_ref())?;
            outside.is_some()
        }
    };
    source_outside(found_outside).map_err(|_| SandboxStoreError::SequenceConflict.into())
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
