//! BSON payloads shared by pool targets and lane releases.

use cma_kit_mongo::integer::signed_value;
use cma_sandbox_domain::OpExecPhase;
use mongodb::bson::{doc, Bson, Document};

use super::op_lease_policy::{
    pool_op_kind_label, pool_op_lease_fences, pool_op_phase_label, PoolOpLeaseFieldError,
};
use crate::warm_pool::{PoolOpKind, PoolOpLease};

/// Serialize the held lease, retaining a distinct originating fence.
// formal: blocked — Render the original lease fields as BSON. | mongodb::bson::Document | pool_op_lease_fences chooses both signed fences and the first refusal. pool_op_kind_label and pool_op_phase_label name the exact strings. | cma store::warm_pools_v2::documents::operation_lease_tests::operation_lease_bson_keeps_its_original_and_write_fences
pub fn encode_pool_op_lease(lease: &PoolOpLease) -> Result<Document, PoolOpLeaseFieldError> {
    let (fence, admitted) = pool_op_lease_fences(lease.op_fence, lease.originating_fence())?;
    let mut doc = doc! {
        "op_id": &lease.op_id,
        "op_kind": pool_op_kind_label(lease.op_kind),
        "op_fence": fence,
        "owner_member": &lease.owner_member,
        "lease_until_ms": lease.lease_until_ms,
        "deadline_at_ms": lease.deadline_at_ms,
        "phase": pool_op_phase_label(lease.phase),
    };
    if let Some(admitted) = admitted {
        doc.insert("admitted_fence", admitted);
    }
    Ok(doc)
}

/// Render the preemption input that the guarded write fills with its new fence.
// formal: blocked — Render the original template fields as BSON. | mongodb::bson::Document | signed_value checks any supplied admitted fence. pool_op_kind_label and pool_op_phase_label name the exact strings. | cma store::warm_pools_v2::documents::operation_lease_tests::preempt_lease_template_leaves_the_write_fence_for_the_driver
pub fn encode_pool_preempt_lease_template(
    op_id: &str,
    op_kind: PoolOpKind,
    owner_member: &str,
    admitted_fence: Option<u64>,
    lease_until_ms: i64,
    deadline_at_ms: i64,
    phase: OpExecPhase,
) -> Result<Document, PoolOpLeaseFieldError> {
    let mut doc = doc! {
        "op_id": op_id,
        "op_kind": pool_op_kind_label(op_kind),
        "owner_member": owner_member,
        "lease_until_ms": lease_until_ms,
        "deadline_at_ms": deadline_at_ms,
        "phase": pool_op_phase_label(phase),
    };
    if let Some(fence) = admitted_fence {
        doc.insert(
            "admitted_fence",
            signed_value(fence).ok_or(PoolOpLeaseFieldError("admitted_fence"))?,
        );
    }
    Ok(doc)
}

/// Read the original optional lease payload, including historical null and missing fields.
// formal: blocked — Decode a stored lease using the existing domain Serde format. | mongodb::bson::Bson and serde::Deserialize | Read the same field and pass the whole document to the same decoder. | cma store::warm_pools_v2::documents::operation_lease_tests::operation_lease_bson_keeps_its_original_and_write_fences
pub fn decode_pool_op_lease(raw: &Document) -> Result<Option<PoolOpLease>, PoolOpLeaseFieldError> {
    match raw.get("op_lease") {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(document)) => {
            mongodb::bson::deserialize_from_document(document.clone())
                .map(Some)
                .map_err(|_| PoolOpLeaseFieldError("op_lease"))
        }
        _ => Err(PoolOpLeaseFieldError("op_lease")),
    }
}
