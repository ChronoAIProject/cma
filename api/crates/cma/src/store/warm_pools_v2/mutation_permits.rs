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
use layer2_core::warm_pool::{PermitAdmission, PoolMutationPermit, PoolOpLease};
use mongodb::bson::{doc, Bson, Document};

use super::documents::{read_i64, read_str, read_u32, read_u64, signed_u64};
use super::{MongoWarmPoolV2Store, WarmPoolV2StoreError};

/// The target field that records the admitted permit.
pub(crate) const PERMIT_FIELD: &str = "mutation_permit";

/// Statuses in which a provider reconcile may be admitted.
const ADMITTING_STATUSES: [&str; 3] = ["preparing", "active", "draining"];

/// Admission, settlement and reading of the one permit a target may record.
#[async_trait]
pub(crate) trait MutationPermitStore: Send + Sync {
    /// Record `permit` for `lease` only while the target is Preparing, Active
    /// or Draining, names exactly that lease with `margin_ms` left at
    /// `now_ms`, carries no greater fence and records no other permit.
    async fn admit_mutation(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        permit: &PoolMutationPermit,
        margin_ms: i64,
        now_ms: i64,
    ) -> Result<PermitAdmission, WarmPoolV2StoreError>;

    /// Clear exactly `permit_id`; `false` when the target records another or none.
    async fn settle_mutation(
        &self,
        pool_id: &str,
        permit_id: &str,
    ) -> Result<bool, WarmPoolV2StoreError>;

    /// The permit the target records, if any.
    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, WarmPoolV2StoreError>;
}

#[async_trait]
impl MutationPermitStore for MongoWarmPoolV2Store {
    async fn admit_mutation(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        permit: &PoolMutationPermit,
        margin_ms: i64,
        now_ms: i64,
    ) -> Result<PermitAdmission, WarmPoolV2StoreError> {
        let fence = signed_u64(lease.op_fence, "op_fence")?;
        let filter = doc! {
            "_id": pool_id,
            "status": { "$in": ADMITTING_STATUSES },
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_fence": fence,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.lease_until_ms": { "$gte": now_ms.saturating_add(margin_ms) },
            "last_op_fence": fence,
            PERMIT_FIELD: { "$exists": false },
        };
        let update = doc! { "$set": { PERMIT_FIELD: encode_permit(permit)? } };
        let admitted = self.targets.update_one(filter, update).await?;
        if admitted.matched_count == 1 {
            return Ok(PermitAdmission::Admitted);
        }
        Ok(match self.mutation_permit(pool_id).await? {
            Some(pending) => PermitAdmission::Pending(pending),
            None => PermitAdmission::Refused,
        })
    }

    async fn settle_mutation(
        &self,
        pool_id: &str,
        permit_id: &str,
    ) -> Result<bool, WarmPoolV2StoreError> {
        let settled = self
            .targets
            .update_one(
                doc! { "_id": pool_id, "mutation_permit.permit_id": permit_id },
                doc! { "$unset": { PERMIT_FIELD: "" } },
            )
            .await?;
        Ok(settled.matched_count == 1)
    }

    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, WarmPoolV2StoreError> {
        let Some(raw) = self
            .targets
            .find_one(doc! { "_id": pool_id })
            .projection(doc! { PERMIT_FIELD: 1 })
            .await?
        else {
            return Ok(None);
        };
        match raw.get(PERMIT_FIELD) {
            None | Some(Bson::Null) => Ok(None),
            Some(Bson::Document(permit)) => decode_permit(permit).map(Some),
            Some(_) => Err(WarmPoolV2StoreError::Invalid(PERMIT_FIELD)),
        }
    }
}

fn encode_permit(permit: &PoolMutationPermit) -> Result<Document, WarmPoolV2StoreError> {
    Ok(doc! {
        "permit_id": &permit.permit_id,
        "op_id": &permit.op_id,
        "op_fence": signed_u64(permit.op_fence, "op_fence")?,
        "owner_member": &permit.owner_member,
        "admitted_at_ms": permit.admitted_at_ms,
        "target_replicas": i64::from(permit.target_replicas),
    })
}

fn decode_permit(raw: &Document) -> Result<PoolMutationPermit, WarmPoolV2StoreError> {
    Ok(PoolMutationPermit {
        permit_id: read_str(raw, "permit_id")?.to_owned(),
        op_id: read_str(raw, "op_id")?.to_owned(),
        op_fence: read_u64(raw, "op_fence")?,
        owner_member: read_str(raw, "owner_member")?.to_owned(),
        admitted_at_ms: read_i64(raw, "admitted_at_ms")?,
        target_replicas: read_u32(raw, "target_replicas")?,
    })
}
