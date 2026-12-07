use std::ops::ControlFlow;

use cma_am_mongo_primitives::guarded::{
    lifecycle_admission_filter, preempt_with_known_fence, PreemptionOutcome,
};
use layer2_core::sandbox_shard_id;
use mongodb::options::ReturnDocument;

use super::merged_finish::{finish_merged_seal, DeferredParentWrite, MergedFinishInput};
use super::*;
use crate::sandbox::native_retire::{RetireAdmission, RetireRequest, RetirementOutcome};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::agent_receiver_pause::{RetirementPause, RetirementReplacement};
use crate::store::native_retirement_action::batch_close::{
    plan_legacy_agents_batch, settle_owned_agents,
};
use crate::store::native_retirement_action::bulk_batch::RetirementWriteBatch;
use crate::store::native_retirement_action::{
    advance_past_migrated_debt, seal_children_and_inventory, slot_release_origin,
    RetirementInventory,
};
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;

pub(in crate::store) struct PendingSeal {
    previous: Document,
    retiring_parent: Option<Document>,
    deferred_parent: Option<DeferredParentWrite>,
    previous_status: SandboxStatus,
    preceding_pause: Option<RetirementPause>,
    preceding_replacement: Option<RetirementReplacement>,
    receipt: RetirementReceipt,
    origin: Origin,
    now: String,
    prefetch: RetirePrefetch,
}

/// W44/W45. Keep authorization evidence, the numbered seal and all child
/// writes in the transaction started by the caller.
pub(in crate::store) async fn seal_in_transaction(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    request: &RetireRequest<'_>,
) -> Result<RetirementOutcome, ApplyError> {
    seal_in_transaction_with_sandbox(store, scope, request, false)
        .await
        .map(|(outcome, _)| outcome)
}

pub(in crate::store) async fn seal_in_transaction_with_sandbox(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    request: &RetireRequest<'_>,
    reject_retained_transition: bool,
) -> Result<(RetirementOutcome, Sandbox), ApplyError> {
    let mut prepared = match scope
        .prepare_retirement_seal(store, request, reject_retained_transition)
        .await?
    {
        ControlFlow::Break(outcome) => return Ok(outcome),
        ControlFlow::Continue(prepared) => prepared,
    };
    let inventory = seal_children_and_inventory(
        store,
        scope,
        &prepared.previous,
        &prepared.origin,
        &prepared.now,
        request.now_ms,
        request.member,
        &mut prepared.prefetch,
    )
    .await?;
    scope
        .finish_retirement_seal(store, prepared, inventory)
        .await
}

pub(in crate::store) async fn prepare_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    request: &RetireRequest<'_>,
    reject_retained_transition: bool,
) -> Result<ControlFlow<(RetirementOutcome, Sandbox), PendingSeal>, ApplyError> {
    let (parent, prefetch) = Parent::load_for_seal(store, tx, request.sandbox_id, request.owner)
        .await?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let lease = match request
        .admit(parent.status, parent.lease.as_ref())
        .map_err(ApplyError::Domain)?
    {
        RetireAdmission::Seal(lease) => {
            if reject_retained_transition
                && (parent.aggregate.revision.checked_add(1).is_none()
                    || parent
                        .aggregate
                        .admitted_retained_runtime_transition()
                        .is_some())
            {
                return Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                    "sandbox cannot transition to retirement",
                )));
            }
            lease
        }
        RetireAdmission::Replay => {
            let lease = parent
                .lease
                .as_ref()
                .ok_or_else(|| corrupt("retirement lease is missing"))?;
            if lease.op_kind != MajorOpKind::RetireSandbox
                || check_fence(
                    &store.sandboxes,
                    tx,
                    request.sandbox_id.as_str(),
                    lease.op_fence,
                )
                .await
                .map_err(guard_error)?
                    != FenceCheck::Current
            {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            let receipt =
                Seal::read(&parent.row, request.sandbox_id, request.owner, lease)?.receipt;
            if parent.status == SandboxStatus::Retired {
                let purge_after = parent
                    .aggregate
                    .purge_after
                    .clone()
                    .ok_or_else(|| corrupt("retirement deadline is missing"))?;
                return Ok(ControlFlow::Break((
                    RetirementOutcome::Retired {
                        receipt,
                        purge_after,
                    },
                    parent.aggregate,
                )));
            }
            return Ok(ControlFlow::Break((
                RetirementOutcome::Replayed(receipt),
                parent.aggregate,
            )));
        }
    };

    let first_fence = lease.op_fence;
    let lease = advance_past_migrated_debt(
        store,
        tx,
        request,
        lease,
        parent.lease.is_some(),
        Some(&prefetch.outbox_debts),
    )
    .await?;
    let preceding_pause = RetirementPause::capture(&parent.row, &parent.aggregate, &lease);
    let preceding_replacement =
        RetirementReplacement::capture(&parent.row, &parent.aggregate, &lease);
    let now = retirement_time(request.now_ms, Duration::ZERO).map_err(ApplyError::Domain)?;
    let receipt = RetirementReceipt {
        sandbox_id: request.sandbox_id.clone(),
        owner: request.owner.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        accepted_at_ms: request.now_ms,
    };
    let origin = origin(&receipt, lease.op_fence);

    let mut fields = status_fields(&parent, SandboxStatus::Retiring, &now)?;
    fields.extend(doc! {
        "owner_slot_released": true,
        "shard_id": i32::from(sandbox_shard_id(request.sandbox_id.as_str())),
        "work_pending": false,
        "work_ready_at": &now,
        "work_lease_expires_at": Bson::Null,
        "record.work.ready_at": &now,
        "record.work.attempts": 0,
    });
    fields.insert(
        SLOT_RELEASE_ORIGIN,
        slot_release_origin(&parent.row, &receipt)?,
    );
    if let Some(predecessor) = parent
        .lease
        .as_ref()
        .filter(|_| lease.op_fence != first_fence)
    {
        fields.extend(doc! {
            "retirement_preemption.predecessor_op_id": &predecessor.op_id,
            "retirement_preemption.predecessor_write_fence": i64::try_from(predecessor.op_fence).map_err(corrupt)?,
            "retirement_preemption.retire_op_id": &receipt.op_id,
            "retirement_preemption.retire_fence": i64::try_from(receipt.op_fence).map_err(corrupt)?,
        });
    }
    let unset_fields = doc! {
        "pending_followup_update": "",
        "rollback_image": "",
        "record.lifecycle.pending_followup_update": "",
        "record.lifecycle.rollback_image": "",
        "record.lifecycle.operation": "",
        "record.lifecycle.runtime_provision": "",
        "record.lifecycle.home_recovery": "",
        "record.lifecycle.paused_notice": "",
        "record.work.lease": "",
        "record.work.retirement_credential_recovery": "",
        "record.failure": "",
    };
    let current_fence = if lease.op_fence == first_fence {
        parent.lease.as_ref().map(|lease| lease.op_fence)
    } else {
        lease.op_fence.checked_sub(1)
    };
    let mut encoded_lease = encode(&lease)?;

    let (retiring_parent, deferred_parent) = if lease.op_fence == first_fence {
        let expected_next = current_fence
            .unwrap_or_default()
            .checked_add(1)
            .ok_or_else(|| corrupt("op_fence exceeds the BSON integer range"))?;
        if expected_next != lease.op_fence {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let previous_seq = match parent.row.get("last_seq") {
            Some(Bson::Int64(seq)) => *seq,
            Some(Bson::Int32(seq)) => i64::from(*seq),
            _ => return Err(corrupt("missing sandbox event sequence")),
        };
        encoded_lease.insert("op_fence", i64::try_from(lease.op_fence).map_err(corrupt)?);
        let mut row = doc! {
            "_id": request.sandbox_id.as_str(),
            "owner": request.owner.as_str(),
            "status": SandboxStatus::Retiring.as_str(),
            "owner_slot_released": true,
            "op_lease": encoded_lease.clone(),
        };
        if let Some(preemption) = parent.row.get("retirement_preemption") {
            row.insert("retirement_preemption", preemption.clone());
        }
        fields.insert("op_lease", encoded_lease);
        let retiring_sandbox = build_retiring_sandbox(parent.aggregate, lease, &now)?;
        (
            Some(row),
            Some(DeferredParentWrite {
                owner: request.owner.clone(),
                previous_status: parent.status,
                current_fence,
                previous_seq,
                set_fields: fields,
                unset_fields,
                retiring_sandbox,
            }),
        )
    } else {
        // Create and retirement serialize on this owner record. Retire releases
        // the slot here without charging or waiting on physical-home cleanup.
        store
            .sandbox_admissions
            .update_one(
                doc! { "_id": request.owner.as_str() },
                doc! {
                    "$inc": { "fence": 1_i64 },
                    "$setOnInsert": { "document_schema_version": DOCUMENT_SCHEMA_VERSION },
                },
            )
            .upsert(true)
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        let mutation = doc! {
            "$set": fields,
            "$unset": unset_fields,
        };
        match preempt_with_known_fence(
            &store.sandboxes,
            tx,
            request.sandbox_id.as_str(),
            current_fence,
            encoded_lease,
            mutation,
        )
        .await
        .map_err(guard_error)?
        {
            PreemptionOutcome::Applied { fence } if fence == lease.op_fence => {}
            _ => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        }
        (None, None)
    };

    Ok(ControlFlow::Continue(PendingSeal {
        previous: parent.row,
        retiring_parent,
        deferred_parent,
        previous_status: parent.status,
        preceding_pause,
        preceding_replacement,
        receipt,
        origin,
        now,
        prefetch,
    }))
}

pub(in crate::store) async fn finish_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    prepared: PendingSeal,
    mut inventory: RetirementInventory,
) -> Result<(RetirementOutcome, Sandbox), ApplyError> {
    let PendingSeal {
        previous: _,
        retiring_parent,
        deferred_parent,
        previous_status,
        preceding_pause,
        preceding_replacement,
        receipt,
        origin,
        now,
        prefetch,
    } = prepared;
    let deferred_agents = inventory.deferred_agents.take();
    let pre_closed_agent_ids = std::mem::take(&mut inventory.pre_closed_agent_ids);
    let workspace_writes = std::mem::take(&mut inventory.workspace_writes);
    let removed_workspace_ids = std::mem::take(&mut inventory.removed_workspace_ids);

    let mut agent_writes = RetirementWriteBatch::default();
    let mut settlements = Vec::new();
    let mut deleted_agent_ids = pre_closed_agent_ids;
    if let Some(deferred) = deferred_agents {
        deleted_agent_ids.extend(deferred.deleted_agent_ids);
        agent_writes.extend(deferred.segmented_writes);
        settlements.extend(deferred.segmented_settlements);
        plan_legacy_agents_batch(
            store,
            tx,
            &origin,
            &deferred.lease,
            deferred.legacy,
            &mut agent_writes,
            &mut settlements,
        )
        .await?;
    }

    let mut debt_writes = RetirementWriteBatch::default();
    let (debts, no_effect) = inventory
        .plan_or_write_debts(
            store,
            tx,
            &origin,
            receipt.accepted_at_ms,
            retiring_parent.as_ref(),
            &mut debt_writes,
        )
        .await?;
    validate_expected_debts(&origin, &debts)?;
    let mut seal = doc! { "receipt": encode(&receipt)? };
    if let Some(pause) = preceding_pause {
        seal.insert("preceding_pause", encode(&pause)?);
    }
    if let Some(replacement) = preceding_replacement {
        seal.insert("preceding_replacement", encode(&replacement)?);
    }
    let child_event_count = deleted_agent_ids
        .len()
        .checked_add(removed_workspace_ids.len())
        .ok_or_else(|| corrupt("retirement event count overflow"))?;
    let event_count = child_event_count
        .checked_add(1)
        .and_then(|count| i64::try_from(count).ok())
        .ok_or_else(|| corrupt("retirement event count overflow"))?;

    let mut kinds = Vec::with_capacity(child_event_count + 1);
    for agent_id in deleted_agent_ids {
        kinds.push(SandboxEventKind::AgentDeleted { agent_id });
    }
    for workspace_id in removed_workspace_ids {
        kinds.push(SandboxEventKind::WorkspaceRemoved { workspace_id });
    }
    kinds.push(SandboxEventKind::StatusChanged {
        from: previous_status,
        to: layer2_core::sandbox::SandboxStatus::Retiring,
    });

    if let Some(deferred) = deferred_parent {
        return finish_merged_seal(
            store,
            tx,
            MergedFinishInput {
                deferred,
                receipt,
                now,
                seal,
                debts,
                no_effect,
                event_count,
                kinds,
                agent_writes,
                workspace_writes,
                debt_writes,
                settlements,
                prefetched_unfinished_commands: prefetch.unfinished_commands,
                prefetched_usage: prefetch.sandbox_usage,
            },
        )
        .await;
    }

    let mut child_batch = RetirementWriteBatch::default();
    child_batch.extend(agent_writes);
    child_batch.extend(workspace_writes);
    child_batch.extend(debt_writes);
    child_batch.execute(&store.client, tx).await?;
    settle_owned_agents(store, tx, &settlements, &now, prefetch.unfinished_commands).await?;

    let filter = lifecycle_admission_filter(
        receipt.sandbox_id.as_str(),
        Some(receipt.op_fence),
        SandboxStatus::Retiring.as_str(),
        crate::store::work_schema::query(doc! {
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "last_seq": { "$type": ["int", "long"], "$gte": 0_i64, "$lte": i64::MAX - event_count },
        }),
    )
    .map_err(guard_error)?;
    let mutation = doc! {
        "$set": {
            SEAL: seal,
            EXPECTED_DEBTS: encode(&debts)?,
            "retirement_no_effect_proofs": mongodb::bson::serialize_to_bson(&no_effect)
                .map_err(corrupt)?,
        },
        "$inc": { "last_seq": event_count },
    };
    let updated = store
        .sandboxes
        .find_one_and_update(filter, mutation)
        .return_document(ReturnDocument::After)
        .comment(Bson::from("lifecycle.transition"))
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let final_seq = updated
        .get_i64("last_seq")
        .map_err(corrupt)
        .and_then(|seq| {
            crate::store::sandbox_mongo::unsigned(seq, "sandbox event sequence").map_err(corrupt)
        })?;
    let first_seq = final_seq
        .checked_sub(child_event_count as u64)
        .filter(|seq| *seq > 0)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    let sandbox = crate::store::sandbox_events::append_after_sandbox_update(
        store,
        tx,
        &updated,
        &receipt.sandbox_id,
        first_seq,
        &now,
        kinds,
        prefetch.sandbox_usage,
    )
    .await?;
    Ok((RetirementOutcome::Sealed(receipt), sandbox))
}
