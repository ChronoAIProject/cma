//! Complete an older two-step operator admission under its original lease.
use super::merged_finish::DeferredParentWrite;
use super::*;
use crate::sandbox::native_retire::{RetireAdmission, RetireRequest};
use crate::store::native_retirement_action::slot_release_origin;
use layer2_core::sandbox::store::operator_retirement_operation_id;
use serde::Deserialize;
use std::ops::ControlFlow;

#[derive(Deserialize)]
struct Admission {
    op_id: String,
    op_fence: u64,
    predecessor: Predecessor,
}

#[derive(Deserialize)]
struct Predecessor {
    status: SandboxStatus,
    revision: u64,
    op_lease: Option<ActiveOpLease>,
}

pub(in crate::store) async fn prepare(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    now_ms: i64,
) -> Result<ControlFlow<RetirementReceipt, PendingSeal>, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let (parent, prefetch) =
        Parent::load_for_seal_with_claim(store, tx, target.sandbox_id, target.owner, None)
            .await?
            .ok_or_else(conflict)?;
    let lease = parent
        .lease
        .as_ref()
        .filter(|lease| {
            lease.op_kind == MajorOpKind::RetireSandbox
                && lease.op_id == target.op_id
                && lease.op_fence == target.write_fence
        })
        .ok_or_else(conflict)?;
    if parent.row.contains_key(SEAL) {
        let seal = Seal::read(&parent.row, target.sandbox_id, target.owner, lease)?;
        return Ok(ControlFlow::Break(seal.receipt));
    }
    prepare_unsealed(store, tx, parent, prefetch, now_ms)
        .await
        .map(ControlFlow::Continue)
}

pub(super) async fn prepare_unsealed(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    parent: Parent,
    prefetch: RetirePrefetch,
    now_ms: i64,
) -> Result<PendingSeal, ApplyError> {
    // A conflict can be resolved by returning an existing Retiring parent.
    // Unproven admission evidence must never qualify for that success path.
    let invalid = || corrupt("unproven operator retirement admission");
    let lease = parent.lease.as_ref().ok_or_else(invalid)?;
    let marker = parent
        .row
        .get_document("operator_retirement_admission")
        .map_err(corrupt)?;
    let previous = marker.get_document("predecessor").map_err(corrupt)?;
    let previous_lease = previous.get("op_lease").ok_or_else(invalid)?.clone();
    let admission: Admission =
        mongodb::bson::deserialize_from_document(marker.clone()).map_err(corrupt)?;
    let predecessor = admission.predecessor;
    let mut prior = parent.aggregate.clone();
    prior.revision = predecessor.revision;
    prior.status = predecessor.status;
    prior.hydrate_operation_lease(predecessor.op_lease.clone());
    if parent.status != SandboxStatus::Retiring
        || predecessor.revision.checked_add(1) != Some(parent.aggregate.revision)
        || operator_retirement_operation_id(&prior) != admission.op_id
        || admission.op_id != lease.op_id
        || admission.op_fence != lease.op_fence
        || parent.row.contains_key(EXPECTED_DEBTS)
        || parent.row.contains_key("retirement_no_effect_proofs")
    {
        return Err(invalid());
    }
    // The admission writer used MongoDB time for successor(). Recover that
    // instant from the immutable deadline and verify the entire original lease.
    let budget = i64::try_from(lease.op_kind.hard_deadline().as_millis()).map_err(corrupt)?;
    let accepted_at_ms = lease
        .deadline_at_ms
        .checked_sub(budget)
        .ok_or_else(invalid)?;
    let request = RetireRequest {
        sandbox_id: &prior.id,
        owner: &prior.owner,
        op_id: &lease.op_id,
        member: &lease.owner_member,
        now_ms: accepted_at_ms,
    };
    if !matches!(
        crate::sandbox::native_retire::admit_retirement(
            &request,
            predecessor.status,
            predecessor.op_lease.as_ref(),
        ),
        Ok(RetireAdmission::Seal(expected)) if expected == *lease)
    {
        return Err(invalid());
    }
    let kind = SandboxEventKind::StatusChanged {
        from: predecessor.status,
        to: SandboxStatus::Retiring,
    };
    let admission_event = store
        .sandbox_events
        .find_one(doc! {
            "sandbox_id": prior.id.as_str(),
            "record.kind": encode(&kind)?,
            "record.appended_at": &parent.aggregate.updated_at,
            "seq": { "$lte": parent.row.get_i64("last_seq").map_err(corrupt)? },
        })
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(invalid)?;
    let event =
        crate::store::sandbox_events::read_event(&admission_event).map_err(ApplyError::Domain)?;
    if event.sandbox_id != prior.id || event.kind != kind {
        return Err(invalid());
    }
    let receipt = RetirementReceipt {
        sandbox_id: prior.id.clone(),
        owner: prior.owner.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        accepted_at_ms,
    };
    let origin = origin(&receipt, lease.op_fence);
    let mut retiring_sandbox = parent.aggregate;
    retiring_sandbox.lifecycle.owner_slot_released = true;
    let release = slot_release_origin(&parent.row, &receipt)?;
    let mut set_fields = doc! {
        "owner_slot_released": true, SLOT_RELEASE_ORIGIN: release,
        "work_pending": false, "work_lease_expires_at": Bson::Null,
    };
    if let Some(home) =
        crate::store::warm_pools_v2::detached_home::unbound_for_retirement(&parent.row, &prior)
            .map_err(ApplyError::Domain)?
    {
        set_fields.insert("record.lifecycle.home", encode(&home)?);
        retiring_sandbox.lifecycle.home = Some(Box::new(home));
    }
    let mut retiring_parent = parent.row.clone();
    retiring_parent.insert("owner_slot_released", true);
    let deferred = DeferredParentWrite {
        owner: prior.owner.clone(),
        previous_status: SandboxStatus::Retiring,
        current_fence: Some(lease.op_fence),
        previous_seq: parent.row.get_i64("last_seq").map_err(corrupt)?,
        admission_guard: doc! {
            "owner": prior.owner.as_str(), "revision": parent.revision,
            "op_lease": parent.row.get_document("op_lease").map_err(corrupt)?,
            "operator_retirement_admission": marker, SEAL: { "$exists": false },
        },
        set_fields,
        unset_fields: doc! {},
        retiring_sandbox,
    };
    // Use only predecessor fields durably retained by the operator transaction.
    // In particular the original Create lease qualifies its mint guard and the
    // failed predecessor status qualifies inherited Home-release evidence.
    let mut inventory_row = parent.row;
    inventory_row.insert("op_lease", previous_lease);
    inventory_row.insert("status", predecessor.status.as_str());
    inventory_row
        .get_document_mut("record")
        .map_err(corrupt)?
        .insert("status", predecessor.status.as_str());
    Ok(PendingSeal {
        previous: inventory_row,
        retiring_parent: Some(retiring_parent),
        deferred_parent: Some(deferred),
        previous_status: SandboxStatus::Retiring,
        preceding_pause: None,
        preceding_replacement: None,
        receipt,
        origin,
        now: retirement_time(now_ms, Duration::ZERO).map_err(ApplyError::Domain)?,
        prefetch,
    })
}

#[cfg(test)]
mod tests;
