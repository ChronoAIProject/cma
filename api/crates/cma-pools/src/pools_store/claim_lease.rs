//! BSON boundary for the claim lease stored by either warm pool claim path.

use cma_kit_mongo::integer::{signed_value, unsigned_value};
use cma_kit_mongo::majority_collection;
use cma_service_migrations::warm_pool_v2::POOL_CLAIM_LEASES;
use mongodb::{
    bson::{doc, Bson, Document},
    options::{DeleteOneModel, InsertOneModel, WriteModel},
    ClientSession, Collection,
};

use super::claim_lease_policy::{
    pool_claim_lease_matches, PoolClaimLeaseIdentity, PoolClaimLeaseLookup,
    PredecessorClaimLeaseLookup,
};
use super::{pool_bson_fields::bson_field_has_type, PoolsStore};
use crate::warm_pool::PoolClaimLease;

impl PoolsStore {
    // formal: no decision — Open the fixed lease collection on the store database.
    pub(super) fn native_claim_leases(&self) -> Collection<Document> {
        majority_collection(&self.database, POOL_CLAIM_LEASES)
    }

    // formal: blocked — Read the supplied claim key in the caller session. | mongodb::ClientSession and BSON | Forward the exact key as _id. | claim_lease_writes_and_detaches_share_the_callers_transaction
    pub async fn native_claim_lease_in_session(
        &self,
        claim_key: &str,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        self.native_claim_leases()
            .find_one(doc! {"_id": claim_key})
            .session(session)
            .await
    }

    // formal: blocked — Read the prepared lease in the caller session. | mongodb::ClientSession and BSON | pool_claim_lease_matches compares each decoded identity field and the signed fence. | prepared_and_predecessor_leases_require_exact_stored_identity
    pub async fn has_prepared_claim_lease_in_session(
        &self,
        plan: &PoolClaimLeaseLookup<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let row = self
            .native_claim_leases()
            .find_one(prepared_claim_lease_filter(plan))
            .session(session)
            .await?;
        Ok(row
            .as_ref()
            .and_then(read_claim_lease_identity)
            .is_some_and(|identity| pool_claim_lease_matches(plan, &identity)))
    }

    // formal: blocked — Execute only the lookup selected by plan_predecessor_claim_lease. | mongodb::ClientSession and BSON | plan_predecessor_claim_lease preserves the complete original identity and selects the lookup frame. | pools_store::claim_lease::tests::predecessor_lookup_preserves_exact_and_key_filters
    pub async fn has_predecessor_claim_lease_in_session(
        &self,
        lookup: &PredecessorClaimLeaseLookup<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let Some(filter) = predecessor_claim_lease_filter(lookup) else {
            return Ok(false);
        };
        let row = self
            .native_claim_leases()
            .find_one(filter)
            .session(session)
            .await?;
        Ok(match lookup {
            PredecessorClaimLeaseLookup::Exact(plan) => row
                .as_ref()
                .and_then(read_claim_lease_identity)
                .is_some_and(|identity| pool_claim_lease_matches(plan, &identity)),
            PredecessorClaimLeaseLookup::ClaimKey(_) => row.is_some(),
            PredecessorClaimLeaseLookup::Skip => false,
        })
    }

    // formal: blocked — Read the presence of a lease for the supplied Sandbox. | mongodb::Collection and BSON | Forward the exact Sandbox text and project only the key. | claim_lease_writes_and_detaches_share_the_callers_transaction
    pub async fn has_native_claim_lease_for_sandbox(
        &self,
        sandbox_id: &str,
    ) -> mongodb::error::Result<bool> {
        Ok(self
            .native_claim_leases()
            .find_one(doc! {"sandbox_id": sandbox_id})
            .projection(doc! {"_id": 1})
            .await?
            .is_some())
    }

    // formal: blocked — Insert the supplied encoded lease using the caller session. | mongodb::ClientSession and BSON | encode_pool_claim_lease supplies the record. | claim_lease_writes_and_detaches_share_the_callers_transaction
    pub async fn insert_native_claim_lease_in_session(
        &self,
        lease: Document,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<()> {
        self.native_claim_leases()
            .insert_one(lease)
            .session(session)
            .await?;
        Ok(())
    }

    // formal: blocked — Encode the supplied lease as one insert model. | mongodb::options::WriteModel | encode_pool_claim_lease supplies the record. | claim_lease_writes_and_detaches_share_the_callers_transaction
    pub fn insert_native_claim_lease_model(&self, lease: Document) -> WriteModel {
        InsertOneModel::builder()
            .namespace(self.native_claim_leases().namespace())
            .document(lease)
            .build()
            .into()
    }

    // formal: blocked — Encode one deletion for the supplied claim and pool keys. | mongodb::options::WriteModel and BSON | Forward both original keys. | claim_lease_writes_and_detaches_share_the_callers_transaction
    pub fn delete_native_claim_lease_model(&self, claim_key: &str, pool_id: &str) -> WriteModel {
        DeleteOneModel::builder()
            .namespace(self.native_claim_leases().namespace())
            .filter(doc! {
                "_id": claim_key,
                "pool_id": pool_id,
                "$expr": bson_field_has_type("$pool_id", "string"),
            })
            .build()
            .into()
    }
}

// formal: blocked — Read exactly the six BSON string fields and an integer fence. | mongodb::bson::Document | No query match or conversion from a floating value establishes the identity. | prepared_and_predecessor_leases_require_exact_stored_identity
fn read_claim_lease_identity(raw: &Document) -> Option<PoolClaimLeaseLookup<'_>> {
    Some(PoolClaimLeaseLookup {
        identity: PoolClaimLeaseIdentity {
            claim_key: raw.get_str("_id").ok()?,
            pool_id: raw.get_str("pool_id").ok()?,
            sandbox_id: raw.get_str("sandbox_id").ok()?,
            owner_id: raw.get_str("owner_id").ok()?,
            claim_name: raw.get_str("claim_name").ok()?,
            op_id: raw.get_str("op_id").ok()?,
        },
        fence: read_integer(raw, "op_fence").ok()?,
    })
}

// formal: blocked — Render the complete claim lease lookup. | mongodb::bson::Document | plan_prepared_pool_claim_lease and plan_predecessor_claim_lease supply the filter fields. | pools_store::claim_lease::tests::prepared_claim_lookup_retains_bson_order_and_signed_fence
fn prepared_claim_lease_filter(plan: &PoolClaimLeaseLookup<'_>) -> Document {
    doc! {
        "_id": plan.identity.claim_key,
        "pool_id": plan.identity.pool_id,
        "sandbox_id": plan.identity.sandbox_id,
        "owner_id": plan.identity.owner_id,
        "claim_name": plan.identity.claim_name,
        "op_id": plan.identity.op_id,
        "op_fence": plan.fence,
    }
}

// formal: blocked — Encode the selected predecessor lookup. | mongodb::bson::Document | plan_predecessor_claim_lease selects the exact, key-only or absent query. | pools_store::claim_lease::tests::predecessor_lookup_preserves_exact_and_key_filters
fn predecessor_claim_lease_filter(lookup: &PredecessorClaimLeaseLookup<'_>) -> Option<Document> {
    match lookup {
        PredecessorClaimLeaseLookup::Exact(plan) => Some(prepared_claim_lease_filter(plan)),
        PredecessorClaimLeaseLookup::ClaimKey(key) => Some(doc! {"_id": *key}),
        PredecessorClaimLeaseLookup::Skip => None,
    }
}

/// Field named by the legacy claim lease codec on refusal.
#[derive(Debug, thiserror::Error)]
#[error("invalid pool claim lease field {0}")]
pub struct ClaimLeaseCodecError(pub &'static str);

// formal: blocked — Validate the lease and encode its eight fields. | mongodb::bson::Document | PoolClaimLease::validate and signed_value qualify the record and signed fence. | claim_lease::claim_lease_codec_preserves_bson_order_and_refusal_precedence
pub fn encode_pool_claim_lease(lease: &PoolClaimLease) -> Result<Document, ClaimLeaseCodecError> {
    lease
        .validate()
        .map_err(|_| ClaimLeaseCodecError("pool_claim_lease"))?;
    let fence = signed_value(lease.op_fence).ok_or(ClaimLeaseCodecError("op_fence"))?;
    Ok(doc! {
        "_id": &lease.claim_key,
        "pool_id": &lease.pool_id,
        "sandbox_id": &lease.sandbox_id,
        "owner_id": &lease.owner_id,
        "claim_name": &lease.claim_name,
        "op_id": &lease.op_id,
        "op_fence": fence,
        "created_at_ms": lease.created_at_ms,
    })
}

// formal: blocked — Decode the stored fields in order and validate the lease. | mongodb::bson::Document | unsigned_value and PoolClaimLease::validate qualify the fence and decoded record. | claim_lease::claim_lease_codec_preserves_bson_order_and_refusal_precedence
pub fn decode_pool_claim_lease(raw: &Document) -> Result<PoolClaimLease, ClaimLeaseCodecError> {
    let text = |field| {
        raw.get_str(field)
            .map(str::to_owned)
            .map_err(|_| ClaimLeaseCodecError(field))
    };
    let lease = PoolClaimLease {
        claim_key: text("_id")?,
        pool_id: text("pool_id")?,
        sandbox_id: text("sandbox_id")?,
        owner_id: text("owner_id")?,
        claim_name: text("claim_name")?,
        op_id: text("op_id")?,
        op_fence: unsigned_value(read_integer(raw, "op_fence")?)
            .ok_or(ClaimLeaseCodecError("op_fence"))?,
        created_at_ms: read_integer(raw, "created_at_ms")?,
    };
    lease
        .validate()
        .map_err(|_| ClaimLeaseCodecError("pool_claim_lease"))?;
    Ok(lease)
}

// formal: blocked — Decode a BSON Int32 or Int64 and preserve the named field refusal. | mongodb::bson::Bson | unsigned_value qualifies the resulting signed fence. | claim_lease::claim_lease_codec_preserves_bson_order_and_refusal_precedence
fn read_integer(raw: &Document, field: &'static str) -> Result<i64, ClaimLeaseCodecError> {
    match raw.get(field) {
        Some(Bson::Int64(value)) => Ok(*value),
        Some(Bson::Int32(value)) => Ok(i64::from(*value)),
        _ => Err(ClaimLeaseCodecError(field)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pools_store::claim_lease_policy::{
        plan_predecessor_claim_lease, plan_prepared_pool_claim_lease,
    };
    use crate::predecessor_retirement::PredecessorGuard;

    #[test]
    fn predecessor_lookup_preserves_exact_and_key_filters() {
        let identity = PoolClaimLeaseIdentity {
            claim_key: "lease",
            pool_id: "pool",
            sandbox_id: "sandbox",
            owner_id: "original-owner",
            claim_name: "claim",
            op_id: "operation",
        };
        let full = plan_predecessor_claim_lease(PredecessorGuard::Open, identity);
        assert_eq!(
            predecessor_claim_lease_filter(&full),
            Some(doc! {
                "_id": "lease",
                "pool_id": "pool",
                "sandbox_id": "sandbox",
                "owner_id": "original-owner",
                "claim_name": "claim",
                "op_id": "operation",
                "op_fence": 1_i64,
            }),
        );
        let key_only = plan_predecessor_claim_lease(PredecessorGuard::Settled, identity);
        assert_eq!(
            predecessor_claim_lease_filter(&key_only),
            Some(doc! {"_id": "lease"})
        );
        let skip = plan_predecessor_claim_lease(PredecessorGuard::Ended, identity);
        assert_eq!(predecessor_claim_lease_filter(&skip), None);
    }

    #[test]
    fn prepared_claim_lookup_retains_bson_order_and_signed_fence() {
        let plan = plan_prepared_pool_claim_lease(
            "claim-key",
            "pool",
            "sandbox",
            "provider-claim",
            "op",
            7,
        )
        .unwrap();
        let expected = doc! {
            "_id": "claim-key",
            "pool_id": "pool",
            "sandbox_id": "sandbox",
            "owner_id": "__cma_system_warm_pool__",
            "claim_name": "provider-claim",
            "op_id": "op",
            "op_fence": 7_i64,
        };
        assert_eq!(
            mongodb::bson::serialize_to_vec(&prepared_claim_lease_filter(&plan)).unwrap(),
            mongodb::bson::serialize_to_vec(&expected).unwrap()
        );
    }
}
