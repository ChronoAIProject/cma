use std::ops::ControlFlow;

use cma_core_store::guarded::{preempt_with_known_fence, PreemptionOutcome};
use cma_core_store::operation_claims::folded_retirement::{
    evaluate_prefetched_claim, FoldedClaim, FoldedClaimDecision, FoldedClaimOutcome,
};
use layer2_core::sandbox_shard_id;

use super::merged_finish::DeferredParentWrite;
use super::*;
use crate::sandbox::native_retire::{
    admit_retirement, RetireAdmission, RetireRequest, RetirementOutcome,
};
use crate::store::agent_log_segments::transaction_scope::{RetirementScope, TransactionScope};
use crate::store::agent_receiver_pause::{RetirementPause, RetirementReplacement};
use crate::store::native_retirement_action::{
    advance_past_migrated_debt, seal_children_and_inventory, slot_release_origin,
};
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;

pub(in crate::store) struct PendingSeal {
    pub(super) previous: Document,
    pub(super) retiring_parent: Option<Document>,
    pub(super) deferred_parent: Option<DeferredParentWrite>,
    pub(super) previous_status: SandboxStatus,
    pub(super) preceding_pause: Option<RetirementPause>,
    pub(super) preceding_replacement: Option<RetirementReplacement>,
    pub(super) receipt: RetirementReceipt,
    pub(super) origin: Origin,
    pub(super) now: String,
    pub(super) prefetch: RetirePrefetch,
}

pub(in crate::store) enum PreparedSeal {
    Pending(Box<PendingSeal>),
    Replayed {
        outcome: RetirementOutcome,
        sandbox: Box<Sandbox>,
    },
    ClaimEarly(FoldedClaimOutcome<RetirementOutcome>),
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
    let prepared = match scope
        .prepare_retirement_seal(store, request, reject_retained_transition)
        .await?
    {
        ControlFlow::Break(outcome) => return Ok(outcome),
        ControlFlow::Continue(prepared) => prepared,
    };
    prepared
        .finish(store, scope, request.now_ms, request.member)
        .await
}

impl PendingSeal {
    pub(in crate::store) async fn finish(
        mut self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        now_ms: i64,
        member: &str,
    ) -> Result<(RetirementOutcome, Sandbox), ApplyError> {
        let inventory = seal_children_and_inventory(
            store,
            scope,
            &self.previous,
            &self.origin,
            &self.now,
            now_ms,
            member,
            &mut self.prefetch,
        )
        .await?;
        scope.finish_retirement_seal(store, self, inventory).await
    }
}

pub(in crate::store) async fn seal_in_transaction_with_claim(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    request: &RetireRequest<'_>,
    reject_retained_transition: bool,
    folded_claim: FoldedClaim<'_>,
) -> Result<FoldedClaimOutcome<RetirementOutcome>, ApplyError> {
    let mut prepared = match scope
        .prepare_retirement_seal_with_claim(
            store,
            request,
            reject_retained_transition,
            Some(&folded_claim),
        )
        .await?
    {
        PreparedSeal::ClaimEarly(outcome) => return Ok(outcome),
        PreparedSeal::Replayed { .. } => return Err(corrupt("claim seal missed replay encoding")),
        PreparedSeal::Pending(prepared) => *prepared,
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
    let (outcome, _, encoded) = scope
        .finish_retirement_seal_with_claim(store, prepared, inventory, Some(&folded_claim))
        .await?;
    let encoded = encoded.ok_or_else(|| corrupt("missing folded operation claim outcome"))?;
    Ok(FoldedClaimOutcome::Committed { outcome, encoded })
}

pub(in crate::store) async fn prepare_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    request: &RetireRequest<'_>,
    reject_retained_transition: bool,
) -> Result<ControlFlow<(RetirementOutcome, Sandbox), PendingSeal>, ApplyError> {
    match prepare_seal_with_claim(store, tx, request, reject_retained_transition, None).await? {
        PreparedSeal::Pending(prepared) => Ok(ControlFlow::Continue(*prepared)),
        PreparedSeal::Replayed { outcome, sandbox } => Ok(ControlFlow::Break((outcome, *sandbox))),
        PreparedSeal::ClaimEarly(_) => Err(corrupt("unexpected claim early return")),
    }
}

pub(in crate::store) async fn prepare_seal_with_claim(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    request: &RetireRequest<'_>,
    reject_retained_transition: bool,
    folded_claim: Option<&FoldedClaim<'_>>,
) -> Result<PreparedSeal, ApplyError> {
    let (mut parent, prefetch) = Parent::load_for_seal_with_claim(
        store,
        tx,
        request.sandbox_id,
        request.owner,
        folded_claim.map(|folded| folded.claim),
    )
    .await?
    .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;

    if folded_claim.is_some() && prefetch.account_erasing {
        return Err(ApplyError::Domain(
            SandboxStoreError::AccountDeletionInProgress,
        ));
    }

    if let (Some(folded), Some(claim_row)) = (folded_claim, prefetch.operation_claim.as_ref()) {
        return Ok(PreparedSeal::ClaimEarly(
            match evaluate_prefetched_claim(folded.claim, claim_row) {
                FoldedClaimDecision::Replay(bytes) => FoldedClaimOutcome::Replayed(bytes),
                FoldedClaimDecision::FingerprintMismatch => FoldedClaimOutcome::FingerprintMismatch,
                FoldedClaimDecision::Fallback => FoldedClaimOutcome::Fallback,
            },
        ));
    }

    let lease = match admit_retirement(request, parent.status, parent.lease.as_ref())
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
            // A legacy operator could commit Retiring before sealing its children.
            // Complete that admission under its original lease in this transaction.
            if parent.status == SandboxStatus::Retiring && !parent.row.contains_key(SEAL) {
                let pending = operator_recovery::prepare_unsealed(
                    store,
                    tx,
                    parent,
                    prefetch,
                    request.now_ms,
                )
                .await?;
                return Ok(PreparedSeal::Pending(Box::new(pending)));
            }
            let receipt =
                Seal::read(&parent.row, request.sandbox_id, request.owner, lease)?.receipt;
            let outcome = if parent.status == SandboxStatus::Retired {
                let purge_after = parent
                    .aggregate
                    .purge_after
                    .clone()
                    .ok_or_else(|| corrupt("retirement deadline is missing"))?;
                RetirementOutcome::Retired {
                    receipt,
                    purge_after,
                }
            } else {
                RetirementOutcome::Replayed(receipt)
            };
            if let Some(folded) = folded_claim {
                // Serialize owner retirement replay against concurrent account deletion
                // on the shared `sandbox_admissions._id = owner` WiredTiger write lock.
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
                let encoded =
                    (folded.encode_outcome)(&parent.aggregate).map_err(ApplyError::Domain)?;
                store
                    .core()
                    .insert_completed_claim(tx, folded.claim, encoded.clone())
                    .await?;
                return Ok(PreparedSeal::ClaimEarly(FoldedClaimOutcome::Committed {
                    outcome,
                    encoded,
                }));
            }
            return Ok(PreparedSeal::Replayed {
                outcome,
                sandbox: Box::new(parent.aggregate),
            });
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
    // Adoption can finish before Create binds its Home. Preserve the same
    // validated receipt in both the parent write and the returned aggregate.
    if let Some(home) = crate::store::warm_pools_v2::detached_home::unbound_for_retirement(
        &parent.row,
        &parent.aggregate,
    )
    .map_err(ApplyError::Domain)?
    {
        fields.insert("record.lifecycle.home", encode(&home)?);
        parent.aggregate.lifecycle.home = Some(Box::new(home));
    }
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
                admission_guard: Document::new(),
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

    Ok(PreparedSeal::Pending(Box::new(PendingSeal {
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
    })))
}
