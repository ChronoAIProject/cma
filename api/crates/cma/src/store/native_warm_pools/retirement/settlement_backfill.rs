//! Bounded, resumable compare-and-set backfill for validated terminal history.
use super::*;
use crate::store::native_prepared::{RETIREMENT_SETTLED_FIELD, RETIREMENT_SETTLED_VERSION};

/// Fixed positive cap on settlement markers stamped per retirement scan pass.
pub(super) const SETTLEMENT_BACKFILL_LIMIT: usize = 256;

const PREPARED_BLOCKED_MSG: &str =
    "A prepared Sandbox reservation still depends on this pool. Allow the reservation to settle.";
const WARM_BLOCKED_MSG: &str =
    "A retained warm Sandbox still depends on this pool. Check the legacy allocation and let it settle.";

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

pub(super) async fn apply_settlement_cas(
    store: &MongoNativeWarmPools,
    collection_name: &str,
    cas_filter: Document,
) -> Result<Option<Document>, WarmPoolError> {
    let id = cas_filter
        .get("_id")
        .cloned()
        .ok_or(WarmPoolError::Unavailable)?;
    let collection = majority_collection::<Document>(&store.database, collection_name);
    let result = collection
        .update_one(
            cas_filter,
            doc! { "$set": { RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION } },
        )
        .await
        .map_err(|_| WarmPoolError::Unavailable)?;
    if result.matched_count == 1 {
        return Ok(None);
    }
    // CAS conflict: reread the row from the majority view so the caller
    // re-validates the current state and holds retirement if it changed or broke.
    let fresh = collection
        .find_one(doc! { "_id": id })
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .ok_or(WarmPoolError::Unavailable)?;
    Ok(Some(fresh))
}

pub(super) async fn scan_prepared(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    image: &str,
    backfill_limit: usize,
) -> Result<Option<RetirementScan>, WarmPoolError> {
    assert!(
        backfill_limit > 0,
        "settlement backfill cap must be positive"
    );
    let (rows, overflowed) = fetch_candidates(
        store,
        crate::store::native_prepared::COLLECTION,
        retirement_prepared_filter(),
    )
    .await?;
    let mut backfilled = 0usize;
    if overflowed {
        // Overflow always holds retirement, while bounded backfill lets large
        // unmarked histories drain safely across passes without skipping invalid rows.
        for document in rows.iter().take(MAX_RECORDS as usize) {
            if backfilled >= backfill_limit {
                break;
            }
            let Ok(row) = crate::store::native_prepared::inspect_for_retirement(document) else {
                continue;
            };
            if row
                .unowned
                .as_ref()
                .is_some_and(|warm| !matches!(warm_blocks(warm, target, image), Ok(false)))
            {
                continue;
            }
            if let Some(cas) = row.backfill_cas {
                let _ = apply_settlement_cas(store, crate::store::native_prepared::COLLECTION, cas)
                    .await;
                backfilled += 1;
            }
        }
        return Err(WarmPoolError::Unavailable);
    }
    for document in &rows {
        let row = crate::store::native_prepared::inspect_for_retirement(document)
            .map_err(|_| WarmPoolError::Unavailable)?;
        if let Some(warm) = &row.unowned {
            if warm_blocks(warm, target, image)? {
                return Ok(Some(deferred(
                    target,
                    "prepared_reservation",
                    PREPARED_BLOCKED_MSG,
                )));
            }
        }
        if backfilled < backfill_limit {
            if let Some(cas) = row.backfill_cas {
                if let Some(fresh) =
                    apply_settlement_cas(store, crate::store::native_prepared::COLLECTION, cas)
                        .await?
                {
                    let reread = crate::store::native_prepared::inspect_for_retirement(&fresh)
                        .map_err(|_| WarmPoolError::Unavailable)?;
                    if let Some(warm) = &reread.unowned {
                        if warm_blocks(warm, target, image)? {
                            return Ok(Some(deferred(
                                target,
                                "prepared_reservation",
                                PREPARED_BLOCKED_MSG,
                            )));
                        }
                    }
                }
                backfilled += 1;
            }
        }
    }
    Ok(None)
}

pub(super) async fn scan_warm(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    image: &str,
    backfill_limit: usize,
) -> Result<Option<RetirementScan>, WarmPoolError> {
    assert!(
        backfill_limit > 0,
        "settlement backfill cap must be positive"
    );
    let (rows, overflowed) =
        fetch_candidates(store, "warm_sandboxes", retirement_warm_filter()).await?;
    let mut backfilled = 0usize;
    if overflowed {
        for document in rows.iter().take(MAX_RECORDS as usize) {
            if backfilled >= backfill_limit {
                break;
            }
            let Ok(row) = crate::store::warm_sandboxes::inspect_for_retirement(document) else {
                continue;
            };
            if !matches!(warm_blocks(&row.warm, target, image), Ok(false)) {
                continue;
            }
            if let Some(cas) = row.backfill_cas {
                let _ = apply_settlement_cas(store, "warm_sandboxes", cas).await;
                backfilled += 1;
            }
        }
        return Err(WarmPoolError::Unavailable);
    }
    for document in &rows {
        let row = crate::store::warm_sandboxes::inspect_for_retirement(document)
            .map_err(|_| WarmPoolError::Unavailable)?;
        if warm_blocks(&row.warm, target, image)? {
            return Ok(Some(deferred(
                target,
                "legacy_warm_sandbox",
                WARM_BLOCKED_MSG,
            )));
        }
        if backfilled < backfill_limit {
            if let Some(cas) = row.backfill_cas {
                if let Some(fresh) = apply_settlement_cas(store, "warm_sandboxes", cas).await? {
                    let reread = crate::store::warm_sandboxes::inspect_for_retirement(&fresh)
                        .map_err(|_| WarmPoolError::Unavailable)?;
                    if warm_blocks(&reread.warm, target, image)? {
                        return Ok(Some(deferred(
                            target,
                            "legacy_warm_sandbox",
                            WARM_BLOCKED_MSG,
                        )));
                    }
                }
                backfilled += 1;
            }
        }
    }
    Ok(None)
}
