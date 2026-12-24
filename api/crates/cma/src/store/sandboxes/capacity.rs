use super::*;
use crate::store::sandbox_admission::AdmissionError;
use layer2_core::sandbox::{SandboxCapacitySnapshot, SandboxQuotaUsage, SandboxStatus};

mod to_cma_core_store;
pub(in crate::store) use to_cma_core_store::charged_owner_slots;
pub(in crate::store) use to_cma_core_store::enforce_owner_physical_limit;
use to_cma_core_store::owner_slot_released;
pub(in crate::store) use to_cma_core_store::quota_usage;

/// The owner CAS protects admission against creates and retirement seals.
/// Failed or retiring rows still occupy physical capacity until exact release.
pub(in crate::store) fn owner_physical_slots(owner: &str) -> Document {
    doc! {
        "owner": owner, "retired_at": Bson::Null,
        "$expr": {"$or": [
            {"$not": [owner_slot_released()]},
            {"$not": [{"$or": [
                {"$eq": [{"$ifNull": ["$record.lifecycle.home.released", false]}, true]},
                {"$and": [
                    {"$eq": ["$status", "failed"]},
                    {"$eq": ["$op_home_released", true]},
                ]},
                {"$and": [
                    {"$eq": ["$op_create_no_home", true]},
                    {"$in": [{"$type": "$record.lifecycle.home"}, ["missing", "null"]]},
                ]},
            ]}]},
        ]},
    }
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    owner: &SubjectId,
) -> Result<SandboxCapacitySnapshot, SandboxStoreError> {
    use layer2_core::platform_service::SandboxQuotaStore;
    let (quota, public_owner_limit) = store
        .read_quota(owner)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    // Group every record charged by admission, including unsupported envelopes.
    // Invalid quota facts fail the whole read instead of disappearing from it.
    let pipeline = vec![
        doc! {"$match": {"owner": owner.as_str(), "retired_at": Bson::Null}},
        doc! {"$group": {
            "_id": {
                "status": "$status",
                "owner_slot_released": owner_slot_released(),
                "valid": {"$and": [
                    {"$in": ["$document_schema_version", super::super::work_schema::SANDBOX_VERSIONS.to_vec()]},
                    {"$eq": ["$status", "$record.status"]},
                    {"$eq": ["$owner", "$record.owner"]},
                    {"$eq": [{"$ifNull": ["$record.retired_at", Bson::Null]}, Bson::Null]},
                ]},
            },
            "count": {"$sum": 1_i64},
        }},
    ];
    let rows: Vec<Document> = store
        .sandboxes
        .aggregate(pipeline)
        .read_concern(mongodb::options::ReadConcern::snapshot())
        .max_time(std::time::Duration::from_secs(5))
        .await
        .map_err(unavailable)?
        .try_collect()
        .await
        .map_err(unavailable)?;
    let mut counts = Vec::new();
    let mut retiring_released = 0;
    for row in rows {
        let invalid = || SandboxStoreError::Corrupt("inconsistent Sandbox capacity".into());
        let key = row.get_document("_id").map_err(|_| invalid())?;
        if !matches!(key.get_bool("valid"), Ok(true)) {
            return Err(invalid());
        }
        let status: SandboxStatus =
            mongodb::bson::deserialize_from_bson(key.get("status").cloned().ok_or_else(invalid)?)
                .map_err(|_| invalid())?;
        if status == SandboxStatus::Retired {
            return Err(invalid());
        }
        let count = match row.get("count") {
            Some(Bson::Int64(value)) => *value,
            Some(Bson::Int32(value)) => i64::from(*value),
            _ => return Err(invalid()),
        };
        if count <= 0 {
            return Err(invalid());
        }
        if key.get_bool("owner_slot_released").map_err(|_| invalid())? {
            if status == SandboxStatus::Retiring {
                retiring_released = count as u64;
            }
        } else {
            counts.push((status, count as u64));
        }
    }
    Ok(SandboxCapacitySnapshot {
        counts,
        retiring_released,
        quota,
        public_owner_limit,
        observed_at: layer2_core::now_rfc3339(),
    })
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
