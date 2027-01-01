//! Server-time eligibility for the existing Sandbox/Workspace work projections.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, DateTime, Document};

use crate::work_lease_renewal::rules::renewal_expiry_millis;

pub mod rules;
use rules::{
    acquisition_deadline, availability_plan, held_expiry_plan, held_work_fence, server_time_test,
    AcquisitionDeadline, StoredTime,
};

pub const LEDGER_MAINTENANCE_FIELD: &str = "ledger_maintenance";

// formal: blocked — Admit ordinary work only without a maintenance hold. | MongoDB filter | The server checks that the field is absent, so a stored null also blocks. | work_claim_authority::ordinary_claim_preserves_exact_bson_deadline_and_fence
pub fn without_ledger_maintenance(mut filter: Document) -> Document {
    // Any persisted hold blocks ordinary work. Only a future authorized
    // maintenance transition can decide when the Sandbox can serve again.
    filter.insert(LEDGER_MAINTENANCE_FIELD, doc! {"$exists": false});
    filter
}

/// Combine with the original revision/parent fence at the acquisition write.
/// Caller time may narrow discovery, but cannot steal a live claim or run work
/// before its persisted due time. The stored canonical string format is intact.
// formal: core — Constrain eligibility by the submitted signed BSON millis. | Timestamp parser and BSON | Reuse the same signed second scaling and encode the server-time comparison. Also decided by work_claim_authority::rules::acquisition_deadline. | work_lease_renewal::rules::renewal_expiry_millis
pub fn eligible(until: &str) -> Result<Document, SandboxStoreError> {
    let until = renewal_expiry_millis(layer2_core::seconds_from_rfc3339(until))
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(availability_filter(Some(until)))
}

// formal: core — Build the ordinary due filter without an acquisition deadline. | MongoDB BSON | Use the due acquisition route and its existing server comparison. | work_claim_authority::rules::acquisition_deadline
pub fn due_unleased() -> Document {
    availability_filter(None)
}

// formal: core — Select due work whose lease is absent or ended, and append a cutoff only when supplied. | MongoDB BSON | Write the proved tests in their order. Also decided by work_claim_authority::rules::acquisition_deadline. | work_claim_authority::rules::availability_plan
fn availability_filter(until: Option<i64>) -> Document {
    let plan = availability_plan();
    let mut conditions = vec![
        doc! {"$and":server_time(plan.ready, "$work_ready_at")},
        doc! {"$or":[
            {"$in":[{"$type":"$work_lease_expires_at"},plan.free_lease_types.to_vec()]},
            {"$and":server_time(plan.ended_lease, "$work_lease_expires_at")},
        ]},
    ];
    if let AcquisitionDeadline::Future(until) = acquisition_deadline(until) {
        conditions.push(doc! {"$gt":[DateTime::from_millis(until),"$$NOW"]});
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

pub const CANONICAL_TIME: &str = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$";

// formal: core — Compare a stored time with the server clock. | MongoDB date conversion | A text that is no date becomes null, and the proved test refuses null. | work_claim_authority::rules::server_time_test
fn server_time(wanted: StoredTime, path: &str) -> Vec<Bson> {
    let test = server_time_test(wanted);
    // Conversion errors become refusal, never BSON type-order authority.
    let date = doc! {"$convert":{"input":path,"to":"date",
    "onError":Bson::Null,"onNull":Bson::Null}};
    let readable = test
        .refuse_unreadable
        .then(|| Bson::Document(doc! {"$ne":[date.clone(),Bson::Null]}));
    let compared = Bson::Document(doc! {(test.operator):[date.clone(),"$$NOW"]});
    readable.into_iter().chain([compared]).collect()
}

// formal: core — Compare a stored integer of milliseconds with the server clock. | BSON integer types | Any other type has no time, and the proved test refuses it. | work_claim_authority::rules::server_time_test
pub(crate) fn integer_server_time(wanted: StoredTime, path: &str) -> Vec<Bson> {
    let test = server_time_test(wanted);
    let readable = test
        .refuse_unreadable
        .then(|| Bson::Document(doc! {"$in":[{"$type":path},["int","long"]]}));
    let compared = Bson::Document(doc! {(test.operator):[path,{"$toLong":"$$NOW"}]});
    readable.into_iter().chain([compared]).collect()
}

// formal: core — Bind the Sandbox work and numbered operation filters to the stored aggregate. | BSON status and operation codecs | Keep exact ordinary holder/fence and existing optional operation fields. | work_claim_authority::rules::held_work_fence
pub fn sandbox_claim(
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
            doc! {"$expr":{"$and":[
                {"$eq":["$op_lease.op_id",{"$literal":&lease.op_id}]},
                {"$eq":["$op_lease.op_kind",{"$literal":kind}]},
                {"$eq":["$op_lease.op_fence",fence]},
                {"$in":[{"$type":"$op_lease.op_fence"},["int","long"]]},
                {"$eq":["$op_lease.owner_member",{"$literal":&lease.owner_member}]},
                {"$eq":["$op_lease.phase",{"$literal":phase}]},
            ]}}
        }
        None => doc! {"$expr":{"$eq":[{"$ifNull":["$op_lease",Bson::Null]},Bson::Null]}},
    };
    Ok(without_ledger_maintenance(doc! {"$and":[filter,operation]}))
}

// formal: core — Bind Workspace work to the stored owner and Sandbox. | BSON status codec | Use the exact held-work rule and add the original mirrored parent identity. | work_claim_authority::rules::held_work_fence
pub fn workspace_claim(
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

// formal: core — Render the exact persisted holder, owner, status and deadline filter. | MongoDB BSON | Verify the ordinary fence bound before assembling the existing comparisons. Also decided by work_claim_authority::rules::held_expiry_plan. | work_claim_authority::rules::held_work_fence
fn held(
    id: &str,
    owner: &str,
    status: Bson,
    holder: &str,
    fence: u64,
) -> Result<Document, SandboxStoreError> {
    let fence = held_work_fence(holder, fence).ok_or(SandboxStoreError::Conflict)?;
    let expiry = held_expiry_plan();
    // Match-query equality can select array elements. Authority must
    // retain the exact scalar holder, fence, and lifecycle status.
    let mut exact = vec![
        Bson::Document(doc! {"$eq":["$record.work.lease.holder",{"$literal":holder}]}),
        Bson::Document(doc! {"$eq":["$record.work.lease.fence",fence]}),
        Bson::Document(doc! {"$in":[{"$type":"$record.work.lease.fence"},["int","long"]]}),
        Bson::Document(doc! {"$eq":["$record.status",{"$literal":status.clone()}]}),
        Bson::Document(doc! {"$eq":["$owner",{"$literal":owner}]}),
        Bson::Document(doc! {"$eq":["$record.owner",{"$literal":owner}]}),
        Bson::Document(doc! {"$eq":[expiry.read,expiry.copy]}),
    ];
    exact.extend(server_time(expiry.expiry, expiry.read));
    Ok(doc! {
        "_id":id,"owner":owner,"record.owner":owner,"work_pending":true,
        "record.status":status,"record.work.lease.holder":holder,
        "record.work.lease.fence":fence,
        "record.lifecycle.checkpoint_capture":Bson::Null,
        "$nor":[{"record.lifecycle.retirement_archive.verified":{"$type":"null"}}],
        "channel_reuse_cleanup_execution":{"$exists":false},
        "owned_workspace_cleanup_admission_v1":{"$exists":false},
        "work_lease_expires_at":{"$regex":CANONICAL_TIME},
        "$expr":{"$and":exact},
    })
}
