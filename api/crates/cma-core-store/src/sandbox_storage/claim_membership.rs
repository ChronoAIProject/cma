//! Read termination evidence for numbered Sandbox claim acquisition.

use super::operation_claim::{claim_termination_batch, claim_termination_member};
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Bson, Document},
    options::{ReadConcern, ReadPreference},
    Collection,
};

/// Check whether the named member has a committed termination marker.
// formal: core — The original member name controls whether the primary majority read runs. | MongoDB find_one | claim_termination_member
pub async fn sandbox_claim_member_terminated(
    members: &Collection<Document>,
    member_id: &str,
) -> Result<bool, SandboxStoreError> {
    if !claim_termination_member(member_id) {
        return Ok(false);
    }
    let row = members
        .find_one(terminated_filter(Bson::String(member_id.to_owned())))
        .projection(doc! {"_id": 1})
        .selection_criteria(ReadPreference::Primary.into())
        .read_concern(ReadConcern::majority())
        .await
        .map_err(unavailable)?;
    Ok(row.is_some())
}

/// Query termination only for owners of live candidate Sandbox operations.
// formal: core — Keep the supplied shard order and query only a nonempty set of decoded member names. | MongoDB distinct and find | claim_termination_member, claim_termination_batch
pub async fn terminated_sandbox_candidate_owners(
    sandboxes: &Collection<Document>,
    members: &Collection<Document>,
    buckets: &[u16],
    local_member: &str,
    now_ms: i64,
) -> Result<Vec<String>, SandboxStoreError> {
    if !claim_termination_batch(buckets) {
        return Ok(Vec::new());
    }
    let owners = sandboxes
        .distinct(
            "op_lease.owner_member",
            candidate_filter(buckets, local_member, now_ms),
        )
        .await
        .map_err(unavailable)?;
    let foreign: Vec<String> = owners
        .into_iter()
        .filter_map(|value| match value {
            Bson::String(member) if claim_termination_member(&member) => Some(member),
            _ => None,
        })
        .collect();
    if !claim_termination_batch(&foreign) {
        return Ok(Vec::new());
    }
    let rows: Vec<Document> = members
        .find(terminated_filter(Bson::Document(doc! {"$in": foreign})))
        .projection(doc! {"_id": 1})
        .selection_criteria(ReadPreference::Primary.into())
        .read_concern(ReadConcern::majority())
        .await
        .map_err(unavailable)?
        .try_collect()
        .await
        .map_err(unavailable)?;
    Ok(rows
        .into_iter()
        .filter_map(|row| row.get_str("_id").ok().map(str::to_owned))
        .collect())
}

// formal: no decision — Encode the supplied scope and clock in the existing BSON filter.
fn candidate_filter(buckets: &[u16], local_member: &str, now_ms: i64) -> Document {
    let buckets: Vec<i32> = buckets.iter().copied().map(i32::from).collect();
    doc! {
        "shard_id": { "$in": buckets },
        "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] },
        "op_lease.phase": { "$in": ["executing", "fencing_rollback"] },
        "op_lease.owner_member": { "$ne": local_member },
        "op_lease.lease_until_ms": { "$gt": now_ms },
    }
}

// formal: no decision — Encode the received ID filter and original server-clock predicate.
fn terminated_filter(id: Bson) -> Document {
    doc! {
        "_id": id,
        "terminated_by_incarnation": { "$type": "string", "$ne": "" },
        "$expr": { "$lte": ["$expires_at", "$$NOW"] },
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_membership_keeps_the_original_distinct_and_termination_filters() {
        assert_eq!(
            candidate_filter(&[9, 2], "am-local", 1_200),
            doc! {
                "shard_id": { "$in": [9_i32, 2_i32] },
                "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] },
                "op_lease.phase": { "$in": ["executing", "fencing_rollback"] },
                "op_lease.owner_member": { "$ne": "am-local" },
                "op_lease.lease_until_ms": { "$gt": 1_200_i64 },
            }
        );
        assert_eq!(
            terminated_filter(Bson::String("am-a".into())),
            doc! {
                "_id": "am-a",
                "terminated_by_incarnation": {"$type": "string", "$ne": ""},
                "$expr": {"$lte": ["$expires_at", "$$NOW"]},
            }
        );
        assert_eq!(
            terminated_filter(Bson::Document(doc! {"$in": ["am-b", "am-a"]})),
            doc! {
                "_id": {"$in": ["am-b", "am-a"]},
                "terminated_by_incarnation": {"$type": "string", "$ne": ""},
                "$expr": {"$lte": ["$expires_at", "$$NOW"]},
            }
        );
    }
}
