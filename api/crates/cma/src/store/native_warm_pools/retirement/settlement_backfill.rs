//! Bounded, resumable transactional backfill for validated terminal history.
use std::future::Future;

use super::*;
use crate::store::native_prepared::{RETIREMENT_SETTLED_FIELD, RETIREMENT_SETTLED_VERSION};
use crate::store::{
    commit_transaction, start_transaction, transaction_terminal::GuardedTerminal as _,
    CommitOutcome,
};
use mongodb::bson::Bson;

/// Fixed positive cap on settlement markers stamped per retirement scan pass.
pub(super) const SETTLEMENT_BACKFILL_LIMIT: usize = 256;

const PREPARED_BLOCKED_MSG: &str =
    "A prepared Sandbox reservation still depends on this pool. Allow the reservation to settle.";
const WARM_BLOCKED_MSG: &str =
    "A retained warm Sandbox still depends on this pool. Check the legacy allocation and let it settle.";

enum InspectedRow {
    AlreadySettled,
    Blocked(RetirementScan),
    NeedsStamp(Document),
}

async fn fetch_candidates(
    store: &MongoNativeWarmPools,
    collection_name: &str,
    filter: Document,
) -> Result<(Vec<Document>, bool), WarmPoolError> {
    let collection = majority_collection::<Document>(&store.database, collection_name);
    let rows: Vec<_> = collection
        .find(filter)
        .limit(MAX_RECORDS + 1)
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .try_collect()
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    let overflowed = rows.len() > MAX_RECORDS as usize;
    Ok((rows, overflowed))
}

fn inspect_prepared(
    document: &Document,
    target: &PoolTarget,
    image: &str,
) -> Result<InspectedRow, WarmPoolError> {
    let row = crate::store::native_prepared::inspect_for_retirement(document)
        .map_err(|_| WarmPoolError::Unavailable)?;
    if let Some(warm) = &row.unowned {
        if warm_blocks(warm, target, image)? {
            return Ok(InspectedRow::Blocked(deferred(
                target,
                "prepared_reservation",
                PREPARED_BLOCKED_MSG,
            )));
        }
    }
    Ok(match row.backfill_cas {
        Some(cas) => InspectedRow::NeedsStamp(cas),
        None => InspectedRow::AlreadySettled,
    })
}

fn inspect_warm(
    document: &Document,
    target: &PoolTarget,
    image: &str,
) -> Result<InspectedRow, WarmPoolError> {
    let row = crate::store::warm_sandboxes::inspect_for_retirement(document)
        .map_err(|_| WarmPoolError::Unavailable)?;
    if warm_blocks(&row.warm, target, image)? {
        return Ok(InspectedRow::Blocked(deferred(
            target,
            "legacy_warm_sandbox",
            WARM_BLOCKED_MSG,
        )));
    }
    Ok(match row.backfill_cas {
        Some(cas) => InspectedRow::NeedsStamp(cas),
        None => InspectedRow::AlreadySettled,
    })
}

/// Reread, run the full Rust validator and target dependency check, and stamp
/// `retirement_settled` inside one snapshot transaction so any concurrent
/// modification — including nested BSON numeric type drift — aborts with a
/// write conflict and holds retirement until a fresh scan re-validates the row.
async fn stamp_in_transaction<I, H, Fut>(
    store: &MongoNativeWarmPools,
    collection_name: &str,
    id: &Bson,
    inspect: I,
    before_update: H,
) -> Result<Option<RetirementScan>, WarmPoolError>
where
    I: Fn(&Document) -> Result<InspectedRow, WarmPoolError>,
    H: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    let mut session = store
        .database
        .client()
        .start_session()
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    start_transaction(&mut session)
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    // Use the base collection inside the snapshot transaction; per-collection
    // concern overrides are rejected inside multi-document transactions.
    let collection = store.database.collection::<Document>(collection_name);
    let fresh = match collection
        .find_one(doc! { "_id": id.clone() })
        .session(&mut session)
        .await
    {
        Ok(Some(doc)) => doc,
        Ok(None) | Err(_) => {
            let _ = session.abort_guarded().await;
            return Err(WarmPoolError::Unavailable);
        }
    };
    let cas = match inspect(&fresh) {
        Ok(InspectedRow::NeedsStamp(cas)) => cas,
        Ok(InspectedRow::AlreadySettled) => {
            let _ = session.abort_guarded().await;
            return Ok(None);
        }
        Ok(InspectedRow::Blocked(scan)) => {
            let _ = session.abort_guarded().await;
            return Ok(Some(scan));
        }
        Err(error) => {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
    };
    before_update().await;
    let update = collection
        .update_one(
            cas,
            doc! { "$set": { RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION } },
        )
        .session(&mut session)
        .await;
    match update {
        Ok(result) if result.matched_count == 1 => {}
        Ok(_) | Err(_) => {
            let _ = session.abort_guarded().await;
            return Err(WarmPoolError::Unavailable);
        }
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(None),
        CommitOutcome::Retry(_) | CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
            Err(WarmPoolError::Unavailable)
        }
    }
}

async fn scan_collection<I>(
    store: &MongoNativeWarmPools,
    collection_name: &str,
    filter: Document,
    backfill_limit: usize,
    inspect: I,
) -> Result<Option<RetirementScan>, WarmPoolError>
where
    I: Fn(&Document) -> Result<InspectedRow, WarmPoolError>,
{
    assert!(
        backfill_limit > 0,
        "settlement backfill cap must be positive"
    );
    let (rows, overflowed) = fetch_candidates(store, collection_name, filter).await?;
    let mut backfilled = 0usize;
    if overflowed {
        // Overflow always holds retirement, while bounded transactional backfill
        // drains valid unmarked history safely across passes.
        for document in rows.iter().take(MAX_RECORDS as usize) {
            if backfilled >= backfill_limit {
                break;
            }
            if matches!(inspect(document), Ok(InspectedRow::NeedsStamp(_))) {
                if let Some(id) = document.get("_id") {
                    let _ = stamp_in_transaction(store, collection_name, id, &inspect, || async {})
                        .await;
                    backfilled += 1;
                }
            }
        }
        return Err(WarmPoolError::Unavailable);
    }
    for document in &rows {
        match inspect(document)? {
            InspectedRow::Blocked(scan) => return Ok(Some(scan)),
            InspectedRow::AlreadySettled => {}
            InspectedRow::NeedsStamp(_) if backfilled < backfill_limit => {
                let id = document.get("_id").ok_or(WarmPoolError::Unavailable)?;
                if let Some(blocked) =
                    stamp_in_transaction(store, collection_name, id, &inspect, || async {}).await?
                {
                    return Ok(Some(blocked));
                }
                backfilled += 1;
            }
            InspectedRow::NeedsStamp(_) => {}
        }
    }
    Ok(None)
}

pub(super) async fn scan_prepared(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    image: &str,
    backfill_limit: usize,
) -> Result<Option<RetirementScan>, WarmPoolError> {
    scan_collection(
        store,
        crate::store::native_prepared::COLLECTION,
        retirement_prepared_filter(),
        backfill_limit,
        |doc| inspect_prepared(doc, target, image),
    )
    .await
}

pub(super) async fn scan_warm(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    image: &str,
    backfill_limit: usize,
) -> Result<Option<RetirementScan>, WarmPoolError> {
    scan_collection(
        store,
        "warm_sandboxes",
        retirement_warm_filter(),
        backfill_limit,
        |doc| inspect_warm(doc, target, image),
    )
    .await
}

#[cfg(test)]
pub(super) async fn stamp_prepared_with_hook<H, Fut>(
    store: &MongoNativeWarmPools,
    id: &Bson,
    target: &PoolTarget,
    image: &str,
    before_update: H,
) -> Result<Option<RetirementScan>, WarmPoolError>
where
    H: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    stamp_in_transaction(
        store,
        crate::store::native_prepared::COLLECTION,
        id,
        |doc| inspect_prepared(doc, target, image),
        before_update,
    )
    .await
}

#[cfg(test)]
pub(super) async fn stamp_warm_with_hook<H, Fut>(
    store: &MongoNativeWarmPools,
    id: &Bson,
    target: &PoolTarget,
    image: &str,
    before_update: H,
) -> Result<Option<RetirementScan>, WarmPoolError>
where
    H: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    stamp_in_transaction(
        store,
        "warm_sandboxes",
        id,
        |doc| inspect_warm(doc, target, image),
        before_update,
    )
    .await
}
