//! Server-time eligibility for the existing Sandbox/Workspace work projections.

use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, DateTime, Document};

pub(super) const LEDGER_MAINTENANCE_FIELD: &str = "ledger_maintenance";

pub(super) fn without_ledger_maintenance(mut filter: Document) -> Document {
    // Any persisted hold blocks ordinary work. Only a future authorized
    // maintenance transition can decide when the Sandbox can serve again.
    filter.insert(LEDGER_MAINTENANCE_FIELD, doc! {"$exists": false});
    filter
}

/// Combine with the original revision/parent fence at the acquisition write.
/// Caller time may narrow discovery, but cannot steal a live claim or run work
/// before its persisted due time. The stored canonical string format is intact.
pub(super) fn eligible(until: &str) -> Result<Document, SandboxStoreError> {
    let until = layer2_core::seconds_from_rfc3339(until)
        .and_then(|seconds| seconds.checked_mul(1000))
        .and_then(|millis| i64::try_from(millis).ok())
        .map(DateTime::from_millis)
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(availability_filter(Some(until)))
}

pub(super) fn due_unleased() -> Document {
    availability_filter(None)
}

fn availability_filter(until: Option<DateTime>) -> Document {
    let mut conditions = vec![
        due("work_ready_at"),
        doc! {"$or":[
            {"$in":[{"$type":"$work_lease_expires_at"},["missing","null"]]},
            due("work_lease_expires_at"),
        ]},
    ];
    if let Some(until) = until {
        conditions.push(doc! {"$gt":[until,"$$NOW"]});
    }
    doc! {
        "work_pending":true,
        "work_ready_at":{"$regex":CANONICAL_TIME},
        "$or":[
            {"work_lease_expires_at":Bson::Null},
            {"work_lease_expires_at":{"$regex":CANONICAL_TIME}},
        ],
        "$expr":{"$and":conditions},
    }
}

pub(super) const CANONICAL_TIME: &str = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$";

fn due(field: &str) -> Document {
    // Conversion errors become refusal, never BSON type-order authority.
    let date = doc! {"$convert":{"input":format!("${field}"),"to":"date",
    "onError":Bson::Null,"onNull":Bson::Null}};
    doc! {"$and":[{"$ne":[date.clone(),Bson::Null]},{"$lte":[date,"$$NOW"]}]}
}

pub(super) fn sandbox_claim(
    claimed: &layer2_core::sandbox::Sandbox,
) -> Result<Document, SandboxStoreError> {
    let lease = claimed
        .work
        .lease
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let filter = held(
        claimed.id.as_str(),
        claimed.owner.as_str(),
        mongodb::bson::serialize_to_bson(&claimed.status)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        &lease.holder,
        lease.fence,
    )?;
    let operation = match claimed.operation_lease() {
        Some(lease) => {
            let kind = mongodb::bson::serialize_to_bson(&lease.op_kind)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let phase = mongodb::bson::serialize_to_bson(&lease.phase)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let fence = i64::try_from(lease.op_fence).map_err(|_| SandboxStoreError::Conflict)?;
            let mut conditions = vec![
                doc! {"$eq":["$op_lease.op_id",{"$literal":&lease.op_id}]},
                doc! {"$eq":["$op_lease.op_kind",{"$literal":kind}]},
                doc! {"$eq":["$op_lease.op_fence",fence]},
                doc! {"$in":[{"$type":"$op_lease.op_fence"},["int","long"]]},
                doc! {"$eq":["$op_lease.owner_member",{"$literal":&lease.owner_member}]},
                doc! {"$eq":["$op_lease.phase",{"$literal":phase}]},
            ];
            // Settled operations retain their identity for later ordinary work.
            // Only an in-flight operation supplies numbered write custody.
            if claimed.in_flight_operation().is_some() {
                conditions.extend([
                    doc! {"$in":[{"$type":"$op_lease.lease_until_ms"},["int","long"]]},
                    doc! {"$gt":["$op_lease.lease_until_ms",{"$toLong":"$$NOW"}]},
                ]);
                if lease.phase == OpExecPhase::Executing {
                    conditions.extend([
                        doc! {"$in":[{"$type":"$op_lease.deadline_at_ms"},["int","long"]]},
                        doc! {"$eq":["$op_lease.deadline_at_ms",lease.deadline_at_ms]},
                        doc! {"$gt":["$op_lease.deadline_at_ms",{"$toLong":"$$NOW"}]},
                    ]);
                }
            }
            doc! {"$expr":{"$and":conditions}}
        }
        None => doc! {"$expr":{"$eq":[{"$ifNull":["$op_lease",Bson::Null]},Bson::Null]}},
    };
    Ok(without_ledger_maintenance(doc! {"$and":[filter,operation]}))
}

pub(super) fn workspace_claim(
    claimed: &layer2_core::sandbox::Workspace,
) -> Result<Document, SandboxStoreError> {
    let lease = claimed
        .work
        .lease
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let filter = held(
        claimed.id.as_str(),
        claimed.owner.as_str(),
        mongodb::bson::serialize_to_bson(&claimed.status)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        &lease.holder,
        lease.fence,
    )?;
    Ok(doc! {"$and":[filter,{
        "sandbox_id":claimed.sandbox_id.as_str(),
        "record.sandbox_id":claimed.sandbox_id.as_str(),
        "$expr":{"$and":[
            {"$eq":["$sandbox_id",{"$literal":claimed.sandbox_id.as_str()}]},
            {"$eq":["$record.sandbox_id",{"$literal":claimed.sandbox_id.as_str()}]},
        ]},
    }]})
}

fn held(
    id: &str,
    owner: &str,
    status: Bson,
    holder: &str,
    fence: u64,
) -> Result<Document, SandboxStoreError> {
    let fence = i64::try_from(fence).map_err(|_| SandboxStoreError::Conflict)?;
    if holder.is_empty() || fence <= 0 {
        return Err(SandboxStoreError::Conflict);
    }
    let current = doc! {"$convert":{"input":"$work_lease_expires_at","to":"date",
    "onError":Bson::Null,"onNull":Bson::Null}};
    Ok(doc! {
        "_id":id,"owner":owner,"record.owner":owner,"work_pending":true,
        "record.status":status.clone(),"record.work.lease.holder":holder,
        "record.work.lease.fence":fence,
        "record.lifecycle.checkpoint_capture":Bson::Null,
        "$nor":[{"record.lifecycle.retirement_archive.verified":{"$type":"null"}}],
        "channel_reuse_cleanup_execution":{"$exists":false},
        "owned_workspace_cleanup_admission_v1":{"$exists":false},
        "work_lease_expires_at":{"$regex":CANONICAL_TIME},
        "$expr":{"$and":[
            // Match-query equality can select array elements. Authority must
            // retain the exact scalar holder, fence, and lifecycle status.
            {"$eq":["$record.work.lease.holder",{"$literal":holder}]},
            {"$eq":["$record.work.lease.fence",fence]},
            {"$in":[{"$type":"$record.work.lease.fence"},["int","long"]]},
            {"$eq":["$record.status",{"$literal":status}]},
            {"$eq":["$owner",{"$literal":owner}]},
            {"$eq":["$record.owner",{"$literal":owner}]},
            {"$eq":["$work_lease_expires_at","$record.work.lease.expires_at"]},
            {"$ne":[current.clone(),Bson::Null]}, {"$gt":[current,"$$NOW"]},
        ]},
    })
}
