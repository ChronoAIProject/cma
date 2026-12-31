//! Whole-Agent sequence-domain proof, independent of lifetime source length.
use super::{
    corrupt, preview_budget::PreviewBudget, read_observation::ReadPort, Head, TransactionLogError,
};
use crate::agent_log_storage::{malformed_source_key, outside_source_range};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, error::ErrorKind, ClientSession, Database};
use std::sync::atomic::{AtomicBool, Ordering};

// formal: open — Classify catalog inspection and refuse any pending index before data reads.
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
    if !pending.is_empty() {
        return Err(SandboxStoreError::Unavailable(
            "Agent log source-key index migration is required".into(),
        )
        .into());
    }
    Ok(())
}

// formal: open — Retain the original acquire/release publication of successful index inspection.
pub async fn require_index_cached<P: ReadPort>(
    database: &Database,
    cache: &AtomicBool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<(), TransactionLogError> {
    if cache.load(Ordering::Acquire) {
        return Ok(());
    }
    require_index(database, budget).await?;
    cache.store(true, Ordering::Release);
    Ok(())
}

// formal: open — Preserve cache qualification, driver error precedence and exact source-row absence.
pub async fn prove<P: ReadPort>(
    database: &Database,
    cache: Option<&AtomicBool>,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<P>>,
    prefetched_outside: Option<bool>,
) -> Result<(), TransactionLogError> {
    let used_cache = match cache {
        Some(cache) => {
            let cached = cache.load(Ordering::Acquire);
            if !cached {
                require_index_cached(database, cache, budget.as_deref_mut()).await?;
            }
            cached
        }
        None => {
            require_index(database, budget.as_deref_mut()).await?;
            false
        }
    };
    // Both source queries join the caller's original data snapshot.
    let source = majority_collection::<Document>(database, "agent_log");
    let malformed = malformed_source_key(&source, &head.agent_id, P::SOURCE_KEY_INDEX, snapshot);
    let malformed = match P::measure_segmented_point(malformed.session(&mut *session)).await {
        Ok(row) => row,
        Err(error) => {
            if used_cache && matches!(error.kind.as_ref(), ErrorKind::Command(_)) {
                if let Some(cache) = cache {
                    cache.store(false, Ordering::Release);
                }
                require_index(database, budget.as_deref_mut()).await?;
            }
            return Err(TransactionLogError::Driver(error));
        }
    };
    if let Some(budget) = budget.as_deref_mut() {
        match &malformed {
            Some(row) => budget.charge_document(row)?,
            None => budget.charge(5)?,
        }
    }
    if malformed.is_some() {
        return Err(corrupt().into());
    }
    if let Some(found_outside) = prefetched_outside {
        if found_outside {
            return Err(SandboxStoreError::SequenceConflict.into());
        }
        return Ok(());
    }
    let outside = outside_source_range(&source, &head.agent_id, head.last_seq, snapshot);
    let outside = P::measure_segmented_point(outside.session(session))
        .await
        .map_err(TransactionLogError::Driver)?;
    if let Some(budget) = budget {
        match &outside {
            Some(row) => budget.charge_document(row)?,
            None => budget.charge(5)?,
        }
    }
    if outside.is_some() {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    Ok(())
}
