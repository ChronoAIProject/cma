//! Definitions that move to `cma-core-store`.

use super::*;

// Phase R and the Retire seal publish the local release in the owner-fenced
// transaction. External settlement and physical-home limits are independent.
pub(super) fn owner_slot_released() -> Document {
    doc! {"$and": [
        {"$in": ["$document_schema_version", super::super::super::work_schema::SANDBOX_VERSIONS.to_vec()]},
        {"$in": ["$status", ["retiring", "failed"]]},
        {"$eq": ["$status", "$record.status"]},
        {"$eq": [{"$type": "$owner"}, "string"]},
        {"$eq": ["$owner", "$record.owner"]},
        {"$eq": [{"$ifNull": ["$record.retired_at", Bson::Null]}, Bson::Null]},
        {"$eq": ["$owner_slot_released", true]},
    ]}
}

pub(in crate::store) fn charged_owner_slots(owner: &str) -> Document {
    doc! {
        "owner": owner, "retired_at": Bson::Null,
        "$expr": {"$not": [owner_slot_released()]},
    }
}

pub(in crate::store) async fn enforce_owner_physical_limit(
    store: &MongoSandboxStore,
    owner: &str,
    live_limit: u16,
    session: &mut ClientSession,
) -> Result<(), AdmissionError> {
    let physical_limit = u64::from(live_limit) * 2;
    let physical = store
        .sandboxes
        .count_documents(owner_physical_slots(owner))
        .limit(physical_limit)
        .session(session)
        .await
        .map_err(AdmissionError::Driver)?;
    tracing::debug!(
        live_limit,
        physical_limit,
        physical,
        "Checked owner physical capacity under the admission fence"
    );
    if physical >= physical_limit {
        return Err(AdmissionError::Domain(
            SandboxStoreError::GlobalCapacityReached,
        ));
    }
    Ok(())
}

pub(in crate::store) async fn quota_usage(
    store: &MongoSandboxStore,
    owner: &str,
    session: &mut ClientSession,
) -> Result<SandboxQuotaUsage, mongodb::error::Error> {
    let mut rows = store
        .sandboxes
        .aggregate([
            doc! {"$match": {"owner": owner, "retired_at": Bson::Null, "status": {"$in": ["active", "retiring"]}}},
            doc! {"$group": {
                "_id": Bson::Null,
                "active": {"$sum": {"$cond": [{"$eq": ["$status", "active"]}, 1_i64, 0_i64]}},
                "retiring": {"$sum": {"$cond": [{"$eq": ["$status", "retiring"]}, 1_i64, 0_i64]}},
                "released": {"$sum": {"$cond": [owner_slot_released(), 1_i64, 0_i64]}},
            }},
        ])
        .max_time(std::time::Duration::from_secs(5))
        .session(&mut *session)
        .await?;
    let Some(row) = rows.next(session).await.transpose()? else {
        return Ok(SandboxQuotaUsage::default());
    };
    let count = |key| row.get_i64(key).unwrap_or_default().max(0) as u64;
    let released = count("released");
    Ok(SandboxQuotaUsage {
        active: count("active"),
        retiring_charged: count("retiring").saturating_sub(released),
        retiring_released: released,
    })
}
