//! Apply the exact numbered Workspace renewal in the caller's transaction.

use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{SandboxStoreError, WorkLeaseGrant},
    Workspace,
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    options::ReturnDocument,
    ClientSession, Collection,
};

use crate::{
    sandbox_storage::signed,
    work_lease_renewal::{rules::renewal_expiry_millis, RenewalError},
};

pub mod rules;
use rules::{
    claim_binding, claim_fence_fields, live_claim, live_claim_fields, numbered_renewal, ClaimField,
    ClaimTest, RenewalGate,
};

#[allow(clippy::too_many_arguments)]
// formal: core — Renew the exact numbered operation and ordinary claim in one collection write. | BSON and MongoDB session | Preserve the caller's guard, checked date, retained operation coordinates and exact driver errors. Also decided by workspace_numbered_renewal::rules::claim_binding, workspace_numbered_renewal::rules::live_claim, workspace_numbered_renewal::rules::numbered_renewal. | work_lease_renewal::rules::renewal_expiry_millis
pub async fn renew_workspace_operation(
    rows: &Collection<Document>,
    claimed: &Workspace,
    operation: &ActiveOpLease,
    identity: Document,
    requested_until: &str,
    session: &mut ClientSession,
    versions: fn() -> Document,
    admission_filter: impl FnOnce(&str, u64, &str, Document) -> Result<Document, SandboxStoreError>,
) -> Result<Option<WorkLeaseGrant>, RenewalError> {
    let requested = renewal_expiry_millis(layer2_core::seconds_from_rfc3339(requested_until))
        .map(DateTime::from_millis)
        .ok_or(SandboxStoreError::Conflict)?;
    let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
        .map_err(|_| SandboxStoreError::Conflict)?;
    let (gates, update) = renewal_documents(requested, lease_ms);
    let mut current = vec![Bson::Document(live_workspace_operation_claim())];
    current.extend(gates);
    let revision =
        signed(claimed.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?;
    let origin = signed(operation.originating_fence(), "Workspace originating fence")
        .map_err(SandboxStoreError::Corrupt)?;
    let kind = mongodb::bson::serialize_to_bson(&operation.op_kind)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let guard = admission_filter(
        claimed.id.as_str(),
        operation.op_fence,
        claimed.status.name(),
        doc! {"$and": [identity, {
            "revision": revision,
            "op_lease.op_id": &operation.op_id,
            "op_lease.op_kind": kind,
            "op_lease.owner_member": &operation.owner_member,
            "workspace_operation_claim.originating_fence": origin,
            "document_schema_version": versions(),
            "$expr": {"$and": current},
        }]},
    )?;
    let row = rows
        .find_one_and_update(guard, vec![doc! {"$set": update}])
        .return_document(ReturnDocument::After)
        .projection(doc! {
            "work_lease_expires_at": 1,
            "remaining_millis": {"$subtract": [{"$toDate": "$work_lease_expires_at"}, "$$NOW"]},
        })
        .session(&mut *session)
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let until = row
        .get_str("work_lease_expires_at")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let remaining = row
        .get_i64("remaining_millis")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(Some(WorkLeaseGrant::new(until.to_owned(), remaining)?))
}

// formal: core — Render the conditions and the values of one renewal. | MongoDB date expressions | Both copies of the work deadline get the same proved value. | workspace_numbered_renewal::rules::numbered_renewal
pub fn renewal_documents(requested: DateTime, lease_ms: i64) -> (Vec<Bson>, Document) {
    let plan = numbered_renewal();
    let next = doc! {"$add": [{"$toLong": "$$NOW"}, lease_ms]};
    let until = doc! {"$dateToString": {
        "format": "%Y-%m-%dT%H:%M:%SZ",
        "date": {(plan.capped): [
            {(plan.kept): [{"$convert": {"input": "$work_lease_expires_at", "to": "date", "onError": Bson::Null, "onNull": Bson::Null}}, requested]},
            {"$toDate": next.clone()},
        ]},
        "timezone": "UTC",
    }};
    let gates = plan.gates.map(|gate| {
        Bson::Document(match gate {
            RenewalGate::LeaseDoesNotShrink => {
                doc! {"$lte": ["$op_lease.lease_until_ms", next.clone()]}
            }
            RenewalGate::RequestIsLater => doc! {"$gt": [requested, "$$NOW"]},
            RenewalGate::DeadlineIsALaterSecond => {
                doc! {"$gt": [until.clone(), {"$dateToString": {
                    "date": "$$NOW", "format": "%Y-%m-%dT%H:%M:%SZ", "timezone": "UTC",
                }}]}
            }
        })
    });
    let mut update = doc! {"op_lease.lease_until_ms": next};
    for copy in plan.copies {
        update.insert(copy, until.clone());
    }
    (gates.to_vec(), update)
}

// formal: core — Name the stored path of each claim field. | BSON field paths | Every field has its own path. Also decided by workspace_numbered_renewal::rules::live_claim_fields. | workspace_numbered_renewal::rules::claim_fence_fields
fn claim_path(field: ClaimField) -> &'static str {
    let fences = claim_fence_fields();
    let live = live_claim_fields();
    match field {
        ClaimField::Status => "$status",
        ClaimField::Operation => "$op_lease",
        ClaimField::Claim => "$workspace_operation_claim",
        ClaimField::LeaseUntil => live.expiry,
        ClaimField::Deadline => "$op_lease.deadline_at_ms",
        ClaimField::ClaimedDeadline => "$workspace_operation_claim.deadline_at_ms",
        ClaimField::WorkFence => live.fences.0,
        ClaimField::OperationId => "$op_lease.op_id",
        ClaimField::ClaimedOperationId => "$workspace_operation_claim.op_id",
        ClaimField::Kind => "$op_lease.op_kind",
        ClaimField::ClaimedKind => "$workspace_operation_claim.op_kind",
        ClaimField::Fence => fences.current,
        ClaimField::ClaimedFence => fences.claimed_current,
        ClaimField::AdmittedFence => fences.admitted,
        ClaimField::ClaimedAdmittedFence => fences.claimed_admitted,
        ClaimField::OriginatingFence => fences.origin,
        ClaimField::Owner => live.holders.0,
        ClaimField::ClaimedOwner => "$workspace_operation_claim.owner_member",
        ClaimField::Phase => "$op_lease.phase",
        ClaimField::ClaimedPhase => "$workspace_operation_claim.phase",
        ClaimField::RecordFence => live.fences.1,
        ClaimField::RecordHolder => live.holders.1,
    }
}

/// The persisted operation must still match the identity captured at acquisition.
/// Ordinary custody can already be restaged inside the takeover transaction.
// formal: core — Match the captured operation and permitted Workspace states. | BSON Document | Write the proved comparisons in their order, the fences as one group. Also decided by workspace_numbered_renewal::rules::claim_labels. | workspace_numbered_renewal::rules::claim_binding
pub fn operation_binding_matches() -> Document {
    let binding = claim_binding();
    let path = claim_path;
    let integer = |field| doc! {"$in": [{"$type": path(field)}, ["int", "long"]]};
    let has_type = |field, name: &str| doc! {"$eq": [{"$type": path(field)}, name]};
    let positive = |field| doc! {"$gt": [path(field), 0_i64]};
    let same = |left, right| doc! {"$eq": [path(left), path(right)]};
    let within_fence = |field| {
        doc! {"$and": [
            integer(field),
            positive(field),
            {"$lte": [path(field), path(ClaimField::Fence)]},
        ]}
    };
    let write = |test| match test {
        ClaimTest::Object(field) => has_type(field, "object"),
        ClaimTest::Integer(field) => integer(field),
        ClaimTest::Text(field) => has_type(field, "string"),
        ClaimTest::NotEmpty(field) => doc! {"$ne": [path(field), ""]},
        ClaimTest::Positive(field) => positive(field),
        ClaimTest::Same(left, right) => same(left, right),
        ClaimTest::WithinFence(field) => within_fence(field),
        ClaimTest::DefaultedSame(field, default, expected) => {
            doc! {"$eq": [{"$ifNull": [path(field), path(default)]}, path(expected)]}
        }
        ClaimTest::BothOrNeither(left, right) => doc! {"$or": [
            {"$and": [has_type(left, "missing"), has_type(right, "missing")]},
            {"$and": [within_fence(left), within_fence(right), same(left, right)]},
        ]},
        ClaimTest::StatusOfKind(pairs) => {
            let pairs = pairs.map(|(status, kind)| {
                doc! {"$and": [
                    {"$eq": [path(ClaimField::Status), status]},
                    {"$eq": [path(ClaimField::Kind), kind]},
                ]}
            });
            doc! {"$or": pairs.to_vec()}
        }
        ClaimTest::PhaseIn(phases) => doc! {"$in": [path(ClaimField::Phase), phases.to_vec()]},
    };
    let mut tests = Vec::from(binding.shape.map(write));
    tests.push(doc! {"$and": Vec::from(binding.fences.map(write))});
    tests.extend(binding.custody.map(write));
    doc! {"$and": tests}
}

// formal: core — Require the bound operation to retain the live ordinary claim. | BSON Document | The binding requires an integer lease end before its comparison. Also decided by workspace_numbered_renewal::rules::claim_binding. | workspace_numbered_renewal::rules::live_claim
pub fn live_workspace_operation_claim() -> Document {
    let live = live_claim();
    let mut tests = vec![operation_binding_matches()];
    let same = |(left, right)| doc! {"$eq": [claim_path(left), claim_path(right)]};
    tests.extend(live.same.map(same));
    tests.push(doc! {(live.lease_operator): [
        claim_path(ClaimField::LeaseUntil),
        {"$toLong": live_claim_fields().clock},
    ]});
    doc! {"$and": tests}
}
