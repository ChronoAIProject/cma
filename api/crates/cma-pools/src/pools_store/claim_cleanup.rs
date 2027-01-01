//! Detach a claim lease from its pool inside the caller's transaction.

use cma_kit_mongo::majority_collection;
use cma_service_migrations::warm_pool_v2::WARM_POOL_TARGETS_V2;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::PoolsStore;
use crate::claim_cleanup_policy::{
    pool_claim_detach_write, pool_write_matched, PoolClaimDetachKind, PoolClaimDetachWrite,
};

/// Why a claim lease could not be detached. The caller aborts its transaction on every variant.
#[derive(Debug, thiserror::Error)]
pub enum PoolClaimDetachError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("stored string")]
    PoolIdType,
    #[error("empty or malformed identity")]
    PoolIdMalformed,
    #[error("warm pool target missing or active_claims underflow")]
    TargetUnmatched,
}

impl PoolsStore {
    /// Delete the lease of a cleaned-up claim and give its place back to the pool.
    ///
    /// The caller has settled the cleanup debt in the same session before. `None` means that the
    /// lease was already gone, and then the pool counter stays as it is.
    /// The caller must abort the transaction when this step returns an error.
    // formal: blocked — Detach the lease of a cleaned-up claim. | mongodb::ClientSession | pool_claim_detach_write plans the write from the stored pool, and pool_write_matched accepts its receipt. | cma outbox::pool_claim_cleanup_tests::guardrail_3_still_terminating_preserves_active_claims_until_confirmed_absent
    pub async fn detach_cleanup_claim_in_session(
        &self,
        session: &mut ClientSession,
        claim_key: &str,
        now_ms: i64,
    ) -> Result<Option<String>, PoolClaimDetachError> {
        self.detach_claim(session, claim_key, PoolClaimDetachKind::Cleanup, now_ms)
            .await
    }

    /// Delete the lease of an adopted claim and give its place back to the pool.
    ///
    /// The caller has settled the claim's guard in the same session before. The target also records
    /// this write as its latest change, and its stored identity is used as it is.
    /// The caller must abort the transaction when this step returns an error.
    // formal: blocked — Detach the lease of an adopted claim. | mongodb::ClientSession | pool_claim_detach_write plans the write from the stored pool, and pool_write_matched accepts its receipt. | cma store::warm_pools_v2::tests::claim_txn_tests::tx_claim_guard_replay_and_adoption_preserve_exact_i64_active_claims
    pub async fn detach_adopted_claim_in_session(
        &self,
        session: &mut ClientSession,
        claim_key: &str,
        now_ms: i64,
    ) -> Result<Option<String>, PoolClaimDetachError> {
        self.detach_claim(session, claim_key, PoolClaimDetachKind::Adoption, now_ms)
            .await
    }

    // formal: blocked — Delete the lease and apply the planned counter write in one session. | mongodb::ClientSession | pool_claim_detach_write plans the write for this kind, and pool_write_matched accepts its receipt. | cma store::warm_pools_v2::tests::claim_txn_tests::fifty_way_adopt_vs_pool_claim_cleanup_race_never_double_decrements
    async fn detach_claim(
        &self,
        session: &mut ClientSession,
        claim_key: &str,
        kind: PoolClaimDetachKind,
        now_ms: i64,
    ) -> Result<Option<String>, PoolClaimDetachError> {
        let deleted = self.native_claim_leases()
            .find_one_and_delete(doc! { "_id": claim_key })
            .session(&mut *session)
            .await?;
        let Some(lease) = deleted else {
            return Ok(None);
        };
        let pool_id = lease
            .get_str("pool_id")
            .map_err(|_| PoolClaimDetachError::PoolIdType)?;
        let write = pool_claim_detach_write(kind, pool_id, now_ms)
            .ok_or(PoolClaimDetachError::PoolIdMalformed)?;
        let (filter, update) = detach_documents(&write);
        let updated = majority_collection::<Document>(&self.database, WARM_POOL_TARGETS_V2)
            .update_one(filter, update)
            .session(session)
            .await?;
        if !pool_write_matched(updated.matched_count) {
            return Err(PoolClaimDetachError::TargetUnmatched);
        }
        Ok(Some(write.pool_id.to_owned()))
    }
}

/// The guarded counter write of one planned detach.
// formal: blocked — Render the planned detach as a filter and an update. | mongodb::bson::Document | pool_claim_detach_write fixes the pool, the smallest counter, the step and both times. | pools_store::claim_cleanup::tests::an_adoption_detach_also_records_the_latest_change
fn detach_documents(write: &PoolClaimDetachWrite<'_>) -> (Document, Document) {
    let mut set = doc! { "last_detached_at_ms": write.detached_at_ms };
    if let Some(updated_at_ms) = write.updated_at_ms {
        set.insert("updated_at_ms", updated_at_ms);
    }
    (
        doc! {
            "_id": write.pool_id,
            "active_claims": { "$gte": write.min_active_claims },
        },
        doc! { "$inc": { "active_claims": write.active_claims_delta }, "$set": set },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cleanup_detach_writes_only_its_counter_and_its_time() {
        let write = pool_claim_detach_write(PoolClaimDetachKind::Cleanup, "pool-a", 41).unwrap();
        let (filter, update) = detach_documents(&write);
        assert_eq!(
            filter,
            doc! { "_id": "pool-a", "active_claims": { "$gte": 1_i64 } }
        );
        assert_eq!(
            update,
            doc! {
                "$inc": { "active_claims": -1_i64 },
                "$set": { "last_detached_at_ms": 41_i64 },
            }
        );
    }

    #[test]
    fn an_adoption_detach_also_records_the_latest_change() {
        let write = pool_claim_detach_write(PoolClaimDetachKind::Adoption, "pool-b", 42).unwrap();
        let (filter, update) = detach_documents(&write);
        assert_eq!(
            filter,
            doc! { "_id": "pool-b", "active_claims": { "$gte": 1_i64 } }
        );
        assert_eq!(
            update,
            doc! {
                "$inc": { "active_claims": -1_i64 },
                "$set": { "last_detached_at_ms": 42_i64, "updated_at_ms": 42_i64 },
            }
        );
    }

    #[test]
    fn a_detach_refusal_names_its_reason() {
        for (refusal, text) in [
            (PoolClaimDetachError::PoolIdType, "stored string"),
            (
                PoolClaimDetachError::PoolIdMalformed,
                "empty or malformed identity",
            ),
            (
                PoolClaimDetachError::TargetUnmatched,
                "warm pool target missing or active_claims underflow",
            ),
        ] {
            assert_eq!(refusal.to_string(), text);
        }
    }
}
