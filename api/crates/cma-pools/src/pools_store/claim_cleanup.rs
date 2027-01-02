//! Detach a claim lease from its pool inside the caller's transaction.

use cma_kit_mongo::majority_collection;
use cma_service_migrations::warm_pool_v2::WARM_POOL_TARGETS_V2;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{pool_bson_fields::bson_field_has_type, PoolsStore};
use crate::claim_cleanup_policy::{
    authorize_claim_detach_pool, pool_claim_detach_write, pool_write_matched,
    CleanupLeasePoolError, PoolClaimDetachKind, PoolClaimDetachWrite,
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
    #[error("pool claim cleanup lease does not belong to the settled pool")]
    DifferentPool,
    #[error("warm pool target missing or active_claims underflow")]
    TargetUnmatched,
}

impl PoolsStore {
    /// Delete the lease of a cleaned-up claim and give its place back to the pool.
    ///
    /// The caller has settled the cleanup debt in the same session before. `None` means that the
    /// lease was already gone, and then the pool counter stays as it is.
    /// The caller must abort the transaction when this step returns an error.
    // formal: blocked — Detach only a lease of the settled pool. | mongodb::ClientSession | authorize_claim_detach_pool binds the stored pool before the counter write. | cleanup_detach_refuses_the_lease_of_another_pool
    pub async fn detach_cleanup_claim_in_session(
        &self,
        session: &mut ClientSession,
        claim_key: &str,
        settled_pool_id: &str,
        now_ms: i64,
    ) -> Result<Option<String>, PoolClaimDetachError> {
        self.detach_claim(
            session,
            claim_key,
            PoolClaimDetachKind::Cleanup,
            settled_pool_id,
            now_ms,
        )
        .await
    }

    /// Delete the lease of an adopted claim and give its place back to the pool.
    ///
    /// The caller has settled the claim's guard in the same session before. The target also records
    /// this write as its latest change, and its stored identity is used as it is.
    /// The caller must abort the transaction when this step returns an error.
    // formal: blocked — Detach the lease of an adopted claim. | mongodb::ClientSession | pool_claim_detach_write plans the write from the stored pool, and pool_write_matched accepts its receipt. | claim_lease_writes_and_detaches_share_the_callers_transaction
    pub async fn detach_adopted_claim_in_session(
        &self,
        session: &mut ClientSession,
        claim_key: &str,
        settled_pool_id: &str,
        now_ms: i64,
    ) -> Result<Option<String>, PoolClaimDetachError> {
        self.detach_claim(
            session,
            claim_key,
            PoolClaimDetachKind::Adoption,
            settled_pool_id,
            now_ms,
        )
        .await
    }

    // formal: blocked — Delete the lease and apply the planned counter write in one session. | mongodb::ClientSession | pool_claim_detach_write plans the write for this kind, and pool_write_matched accepts its receipt. | claim_lease_writes_and_detaches_share_the_callers_transaction
    async fn detach_claim(
        &self,
        session: &mut ClientSession,
        claim_key: &str,
        kind: PoolClaimDetachKind,
        settled_pool_id: &str,
        now_ms: i64,
    ) -> Result<Option<String>, PoolClaimDetachError> {
        let Some(lease) = self
            .native_claim_lease_in_session(claim_key, session)
            .await?
        else {
            return Ok(None);
        };
        let pool_id = lease
            .get_str("pool_id")
            .map_err(|_| PoolClaimDetachError::PoolIdType)?;
        authorize_claim_detach_pool(kind, settled_pool_id, pool_id).map_err(
            |error| match error {
                CleanupLeasePoolError::Malformed => PoolClaimDetachError::PoolIdMalformed,
                CleanupLeasePoolError::DifferentPool => PoolClaimDetachError::DifferentPool,
            },
        )?;
        let deleted = self
            .native_claim_leases()
            .delete_one(doc! {
                "_id": claim_key,
                "pool_id": pool_id,
                "$expr": bson_field_has_type("$pool_id", "string"),
            })
            .session(&mut *session)
            .await?;
        if !pool_write_matched(deleted.deleted_count) {
            return Err(PoolClaimDetachError::DifferentPool);
        }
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
