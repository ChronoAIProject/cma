//! Provider mutation permits on `warm_pool_targets_v2` rows.
//!
//! A reconcile records its permit on the target row before its first provider
//! mutation, and the `Removing` and `Retired` edges require that the row
//! records none. Both are writes to the same row on the primary, so they are
//! ordered: once removal commits no permit is admitted, and while a permit is
//! recorded removal cannot commit. Each permit is one conditional update, not
//! a transaction, and no other write replaces the row, so it survives every
//! other target update.
use async_trait::async_trait;
use cma_kit_mongo::integer::{signed_value, unsigned_value};

use crate::claim_cleanup_policy::pool_write_matched;
use crate::mutation_permit_bridge::MutationPermitStore;
use crate::warm_pool::{PermitAdmission, PoolMutationPermit, PoolOpLease};
use mongodb::bson::{doc, Bson, Document};

use super::mutation_permit_policy::{
    mutation_permit_replicas, pending_mutation_permit, plan_mutation_permit_admission,
    MutationPermitAdmission,
};
use super::PoolsStore;

/// The target field that records the admitted permit.
pub const MUTATION_PERMIT_FIELD: &str = "mutation_permit";

/// Refusal while reading or writing the stored mutation permit.
#[derive(Debug, thiserror::Error)]
pub enum PoolMutationPermitError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid mutation permit field {0}")]
    Invalid(&'static str),
}

#[async_trait]
impl MutationPermitStore for PoolsStore {
    type Error = PoolMutationPermitError;

    // formal: blocked — Admit the planned lease in one write and read back only on a missed write. | mongodb::Collection and BSON | plan_mutation_permit_admission fixes the filter. pool_write_matched and pending_mutation_permit fix the two exclusive write and readback paths. | pools_store::mutation_permits::tests::permit_admission_keeps_the_full_lease_filter
    async fn admit_mutation(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        permit: &PoolMutationPermit,
        margin_ms: i64,
        now_ms: i64,
    ) -> Result<PermitAdmission, PoolMutationPermitError> {
        let plan = plan_mutation_permit_admission(
            pool_id,
            &lease.op_id,
            &lease.owner_member,
            lease.op_fence,
            now_ms,
            margin_ms,
        )
        .ok_or(PoolMutationPermitError::Invalid("op_fence"))?;
        let filter = permit_admission_filter(&plan);
        let update = doc! { "$set": { MUTATION_PERMIT_FIELD: encode_permit(permit)? } };
        let admitted = self.native_targets().update_one(filter, update).await?;
        if pool_write_matched(admitted.matched_count) {
            return Ok(PermitAdmission::Admitted);
        }
        Ok(pending_mutation_permit(
            self.mutation_permit(pool_id).await?,
        ))
    }

    // formal: blocked — Clear exactly the named permit and check the write receipt. | mongodb::Collection and BSON | pool_write_matched fixes the successful count. | pools_store::mutation_permits::tests::permit_settlement_names_the_original_attempt
    async fn settle_mutation(
        &self,
        pool_id: &str,
        permit_id: &str,
    ) -> Result<bool, PoolMutationPermitError> {
        let settled = self
            .native_targets()
            .update_one(
                permit_settlement_filter(pool_id, permit_id),
                doc! { "$unset": { MUTATION_PERMIT_FIELD: "" } },
            )
            .await?;
        Ok(pool_write_matched(settled.matched_count))
    }

    // formal: blocked — Interpret the stored permit field or the absence of a permit. | mongodb::Collection and BSON | decode_permit checks the stored fields in their original order. | pools_store::mutation_permits::tests::permit_codec_preserves_signed_fields_and_refusal_order
    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, PoolMutationPermitError> {
        let Some(raw) = self
            .native_targets()
            .find_one(doc! { "_id": pool_id })
            .projection(doc! { MUTATION_PERMIT_FIELD: 1 })
            .await?
        else {
            return Ok(None);
        };
        decode_permit_field(&raw)
    }
}

// formal: no decision — Encode both supplied identities as the settlement filter.
fn permit_settlement_filter(pool_id: &str, permit_id: &str) -> Document {
    doc! { "_id": pool_id, "mutation_permit.permit_id": permit_id }
}

// formal: blocked — Read the stored permit field. | mongodb::bson::Bson | decode_permit preserves the original permit and refusal field. | pools_store::mutation_permits::tests::permit_read_uses_the_existing_bson_field_types
fn decode_permit_field(
    raw: &Document,
) -> Result<Option<PoolMutationPermit>, PoolMutationPermitError> {
    match raw.get(MUTATION_PERMIT_FIELD) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(permit)) => decode_permit(permit).map(Some),
        Some(_) => Err(PoolMutationPermitError::Invalid(MUTATION_PERMIT_FIELD)),
    }
}

// formal: blocked — Render the computed admission frame. | mongodb::bson::Document | plan_mutation_permit_admission fixes the lease, status set and cutoff. | pools_store::mutation_permits::tests::permit_admission_keeps_the_full_lease_filter
fn permit_admission_filter(plan: &MutationPermitAdmission<'_>) -> Document {
    doc! {
        "_id": plan.pool_id,
        "status": { "$in": plan.admitting_statuses },
        "op_lease.op_id": plan.operation,
        "op_lease.op_fence": plan.fence,
        "op_lease.owner_member": plan.owner,
        "op_lease.lease_until_ms": { "$gte": plan.minimum_lease_until_ms },
        "last_op_fence": plan.fence,
        MUTATION_PERMIT_FIELD: { "$exists": false },
    }
}

// formal: blocked — Encode the supplied permit fields in stored order. | mongodb::bson::Document | signed_value fixes the representable fence. | pools_store::mutation_permits::tests::permit_codec_preserves_signed_fields_and_refusal_order
fn encode_permit(permit: &PoolMutationPermit) -> Result<Document, PoolMutationPermitError> {
    Ok(doc! {
        "permit_id": &permit.permit_id,
        "op_id": &permit.op_id,
        "op_fence": signed_value(permit.op_fence).ok_or(PoolMutationPermitError::Invalid("op_fence"))?,
        "owner_member": &permit.owner_member,
        "admitted_at_ms": permit.admitted_at_ms,
        "target_replicas": i64::from(permit.target_replicas),
    })
}

// formal: blocked — Decode each stored permit field and keep the first refusal. | mongodb::bson::Document | unsigned_value qualifies the observed fence and mutation_permit_replicas bounds the stored target count. | pools_store::mutation_permits::tests::permit_codec_preserves_signed_fields_and_refusal_order
fn decode_permit(raw: &Document) -> Result<PoolMutationPermit, PoolMutationPermitError> {
    Ok(PoolMutationPermit {
        permit_id: read_str(raw, "permit_id")?.to_owned(),
        op_id: read_str(raw, "op_id")?.to_owned(),
        op_fence: unsigned_value(read_integer(raw, "op_fence")?)
            .ok_or(PoolMutationPermitError::Invalid("op_fence"))?,
        owner_member: read_str(raw, "owner_member")?.to_owned(),
        admitted_at_ms: read_integer(raw, "admitted_at_ms")?,
        target_replicas: mutation_permit_replicas(read_integer(raw, "target_replicas")?)
            .ok_or(PoolMutationPermitError::Invalid("target_replicas"))?,
    })
}

// formal: blocked — Interpret BSON Int32 and Int64 without changing the stored number. | mongodb::bson::Bson | The unchanged field name identifies a type refusal. | pools_store::mutation_permits::tests::permit_codec_preserves_signed_fields_and_refusal_order
fn read_integer(raw: &Document, field: &'static str) -> Result<i64, PoolMutationPermitError> {
    match raw.get(field) {
        Some(Bson::Int32(value)) => Ok(i64::from(*value)),
        Some(Bson::Int64(value)) => Ok(*value),
        _ => Err(PoolMutationPermitError::Invalid(field)),
    }
}

// formal: no decision — Forward the field to the BSON string reader and preserve the refusal field.
fn read_str<'a>(
    raw: &'a Document,
    field: &'static str,
) -> Result<&'a str, PoolMutationPermitError> {
    raw.get_str(field)
        .map_err(|_| PoolMutationPermitError::Invalid(field))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permit_admission_keeps_the_full_lease_filter() {
        let plan =
            plan_mutation_permit_admission("pool", "reconcile", "member-a", 1, 80, 20).unwrap();
        assert_eq!(
            permit_admission_filter(&plan),
            doc! {
                "_id": "pool",
                "status": { "$in": ["preparing", "active", "draining"] },
                "op_lease.op_id": "reconcile",
                "op_lease.op_fence": 1_i64,
                "op_lease.owner_member": "member-a",
                "op_lease.lease_until_ms": { "$gte": 100_i64 },
                "last_op_fence": 1_i64,
                "mutation_permit": { "$exists": false },
            }
        );
    }

    #[test]
    fn permit_settlement_names_the_original_attempt() {
        assert_eq!(
            permit_settlement_filter("pool", "first-attempt"),
            doc! { "_id": "pool", "mutation_permit.permit_id": "first-attempt" },
        );
    }

    #[test]
    fn permit_read_uses_the_existing_bson_field_types() {
        for raw in [doc! {}, doc! {"mutation_permit": Bson::Null}] {
            assert_eq!(decode_permit_field(&raw).unwrap(), None);
        }
        assert!(matches!(
            decode_permit_field(&doc! {"mutation_permit": true}),
            Err(PoolMutationPermitError::Invalid("mutation_permit"))
        ));
    }

    #[test]
    fn permit_codec_preserves_signed_fields_and_refusal_order() {
        let permit = PoolMutationPermit {
            permit_id: "permit".into(),
            op_id: "operation".into(),
            op_fence: 7,
            owner_member: "member".into(),
            admitted_at_ms: -4,
            target_replicas: 3,
        };
        let stored = encode_permit(&permit).unwrap();
        let expected = doc! {
            "permit_id": "permit",
            "op_id": "operation",
            "op_fence": 7_i64,
            "owner_member": "member",
            "admitted_at_ms": -4_i64,
            "target_replicas": 3_i64,
        };
        assert_eq!(
            mongodb::bson::serialize_to_vec(&stored).unwrap(),
            mongodb::bson::serialize_to_vec(&expected).unwrap(),
        );
        let mut historical = expected;
        historical.insert("op_fence", 7_i32);
        historical.insert("admitted_at_ms", -4_i32);
        historical.insert("target_replicas", 3_i32);
        assert_eq!(decode_permit(&historical).unwrap(), permit);
        historical.insert("op_fence", -1_i64);
        historical.remove("owner_member");
        assert!(matches!(
            decode_permit(&historical),
            Err(PoolMutationPermitError::Invalid("op_fence"))
        ));
    }
}
