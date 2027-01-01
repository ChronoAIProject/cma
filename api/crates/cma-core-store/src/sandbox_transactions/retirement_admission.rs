//! Admit a retirement in the caller's transaction and prepare the parent write of its seal.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::{sandbox_shard_id, OperationClaim, SubjectId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;
use serde::Serialize;

use super::operator_recovery::{
    OperatorRecoveryCalls, RecoveredRetirement, SEAL, SLOT_RELEASE_ORIGIN,
};
use super::retirement_finish::{owner_lock, DeferredParentWrite};
use super::retirement_seal::rules::retirement_aggregate_revision;
use super::retirement_seal::{
    retirement_status_fields, RetireAdmission, RetireRequest, RetirementOutcome, RetirementParent,
    RetirementReceipt,
};
use super::{conflict, corrupt, fence_out_of_range, ApplyError};
use crate::agent_commands::records::integer;
use crate::guarded::{check_fence, preempt_with_known_fence};
use crate::home_backups::codec_rules::home_backup_signed_counter;
use crate::operation_claims::folded_retirement::{
    evaluate_prefetched_claim, FoldedClaim, FoldedClaimOutcome,
};
use crate::sandbox_storage::retirement_prefetch::RetirePrefetch;
use crate::CoreStore;

pub mod rules;
use rules::{
    claim_gate, moved_fence_is_written, replaced_predecessor, replay_answer, replay_hold,
    retained_change_refuses, seal_fence, stored_claim_answer, ClaimGate, ReplayAnswer, ReplayHold,
    SealFence,
};

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;
type Loaded = (RetirementParent, RetirePrefetch);
/// The proof of an operation that this retirement ends, encoded for its seal.
type Preceding = Option<Result<Document, ApplyError>>;

/// An admitted retirement whose children are not closed yet.
pub struct PendingRetirement {
    /// The parent row before this retirement.
    pub previous: Document,
    /// The row that the inventory is read from while the parent write waits.
    pub retiring_parent: Option<Document>,
    pub deferred_parent: Option<DeferredParentWrite>,
    pub previous_status: SandboxStatus,
    pub preceding_pause: Preceding,
    pub preceding_replacement: Preceding,
    pub receipt: RetirementReceipt,
    pub now: String,
    pub prefetch: RetirePrefetch,
}

/// What the admission of a retirement found.
pub enum AdmittedRetirement {
    Pending(Box<PendingRetirement>),
    Replayed {
        outcome: RetirementOutcome,
        sandbox: Box<Sandbox>,
    },
    /// The operation claim has its answer. Nothing is left to seal.
    Answered(FoldedClaimOutcome<RetirementOutcome>),
}

/// The steps that the owners of the policy, the debts, the Pause and the Home keep.
pub struct RetirementAdmissionCalls<S> {
    /// Read the parent and everything that its seal needs.
    pub load: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a RetireRequest<'a>,
        Option<&'a OperationClaim>,
    ) -> Step<'a, Option<Loaded>>,
    /// Decide whether this request starts a retirement or repeats one.
    pub admit: fn(
        &RetireRequest<'_>,
        SandboxStatus,
        Option<&ActiveOpLease>,
    ) -> Result<RetireAdmission, SandboxStoreError>,
    /// Read the receipt of a sealed parent and check its debts.
    pub sealed_receipt: fn(
        &RetirementParent,
        &RetireRequest<'_>,
        &ActiveOpLease,
    ) -> Result<RetirementReceipt, ApplyError>,
    /// Move the lease past every fence that an older debt has taken.
    /// The last value tells whether the parent has a lease, with the debts read ahead.
    pub pass_older_debts: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a RetireRequest<'a>,
        ActiveOpLease,
        (bool, &'a [Document]),
    ) -> Step<'a, ActiveOpLease>,
    /// The Pause and the replacement that this lease ends.
    pub preceding: fn(&RetirementParent, &ActiveOpLease) -> (Preceding, Preceding),
    /// Write a time in milliseconds as the store keeps it.
    pub time: fn(i64) -> Result<String, SandboxStoreError>,
    /// The release of the owner's slot, the Home and the older admission of an operator.
    pub recovery: OperatorRecoveryCalls,
}

// formal: no decision — Encode one value as a document and keep the encoder's error text.
fn encode(value: &impl Serialize) -> Result<Document, ApplyError> {
    mongodb::bson::serialize_to_document(value).map_err(corrupt)
}

#[doc(hidden)]
// formal: core — Refuse a fence that MongoDB cannot store with the text of the standard conversion. | home_backups::codec_rules::home_backup_signed_counter
pub fn signed(fence: u64) -> Result<i64, ApplyError> {
    home_backup_signed_counter(fence, fence_out_of_range)
}

impl CoreStore {
    /// Admit a retirement, or answer it from its claim or from the retirement that it repeats.
    // formal: blocked — Ask the claim, then the policy, and only then prepare a new seal. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_admission::rules::claim_gate, sandbox_transactions::retirement_admission::rules::stored_claim_answer and sandbox_transactions::retirement_admission::rules::retained_change_refuses. | retirement_admission::a_claim_answers_before_the_admission
    pub async fn admit_retirement<S>(
        &self,
        store: &S,
        session: &mut ClientSession,
        request: &RetireRequest<'_>,
        keep_retained_change: bool,
        claim: Option<&FoldedClaim<'_>>,
        calls: &RetirementAdmissionCalls<S>,
    ) -> Result<AdmittedRetirement, ApplyError> {
        let wanted = claim.map(|folded| folded.claim);
        let (parent, prefetch) = (calls.load)(store, session, request, wanted)
            .await?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let stored = prefetch.operation_claim.as_ref();
        match claim_gate(claim, prefetch.account_erasing, stored) {
            ClaimGate::Erasing => {
                let refusal = SandboxStoreError::AccountDeletionInProgress;
                return Err(ApplyError::Domain(refusal));
            }
            ClaimGate::Stored(folded, row) => {
                let decision = evaluate_prefetched_claim(folded.claim, row);
                return Ok(AdmittedRetirement::Answered(stored_claim_answer(decision)));
            }
            ClaimGate::Open => {}
        }
        let admission = (calls.admit)(request, parent.status, parent.lease.as_ref());
        let lease = match admission.map_err(ApplyError::Domain)? {
            RetireAdmission::Seal(lease) => lease,
            RetireAdmission::Replay => {
                let loaded = (parent, prefetch);
                return self
                    .replay_retirement(session, request, loaded, claim, calls)
                    .await;
            }
        };
        let aggregate = &parent.aggregate;
        let admitted = aggregate.admitted_retained_runtime_transition();
        if retained_change_refuses(keep_retained_change, aggregate.revision, admitted) {
            let refusal = "sandbox cannot transition to retirement";
            let refusal = SandboxStoreError::InvalidTransaction(refusal);
            return Err(ApplyError::Domain(refusal));
        }
        self.start_retirement(store, session, request, lease, (parent, prefetch), calls)
            .await
            .map(|pending| AdmittedRetirement::Pending(Box::new(pending)))
    }

    /// Answer a repeated request from the retirement that the parent holds.
    // formal: blocked — Check the lease and its fence before the seal is read, and store the answer under the operation claim. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_admission::rules::replay_hold and sandbox_transactions::retirement_admission::rules::replay_answer. | retirement_admission::a_repeated_request_is_answered_by_the_status
    async fn replay_retirement<S>(
        &self,
        session: &mut ClientSession,
        request: &RetireRequest<'_>,
        (parent, prefetch): Loaded,
        claim: Option<&FoldedClaim<'_>>,
        calls: &RetirementAdmissionCalls<S>,
    ) -> Result<AdmittedRetirement, ApplyError> {
        let lease = parent.lease.as_ref();
        let lease = lease.ok_or_else(|| corrupt("retirement lease is missing"))?;
        let mut fence = None;
        loop {
            match replay_hold(lease.op_kind, fence) {
                ReplayHold::CheckFence => {
                    let id = request.sandbox_id.as_str();
                    fence =
                        Some(check_fence(&self.sandboxes(), session, id, lease.op_fence).await?);
                }
                ReplayHold::Held => break,
                ReplayHold::Conflict => return Err(conflict()),
            }
        }
        let answer = replay_answer(parent.status, parent.row.contains_key(SEAL));
        // A legacy operator could commit Retiring before sealing its children.
        // Complete that admission under its original lease in this transaction.
        if answer == ReplayAnswer::CompleteAdmission {
            return self
                .complete_operator_admission(session, (parent, prefetch), request.now_ms, calls)
                .await
                .map(|pending| AdmittedRetirement::Pending(Box::new(pending)));
        }
        let receipt = (calls.sealed_receipt)(&parent, request, lease)?;
        let sandbox = parent.aggregate;
        let outcome = if answer == ReplayAnswer::Retired {
            let purge_after = sandbox.purge_after.clone();
            RetirementOutcome::Retired {
                receipt,
                purge_after: purge_after
                    .ok_or_else(|| corrupt("retirement deadline is missing"))?,
            }
        } else {
            RetirementOutcome::Replayed(receipt)
        };
        let Some(folded) = claim else {
            let sandbox = Box::new(sandbox);
            return Ok(AdmittedRetirement::Replayed { outcome, sandbox });
        };
        // Serialize owner retirement replay against concurrent account deletion
        // on the shared `sandbox_admissions._id = owner` WiredTiger write lock.
        self.lock_owner(session, request.owner).await?;
        let encoded = (folded.encode_outcome)(&sandbox).map_err(ApplyError::Domain)?;
        self.insert_completed_claim(session, folded.claim, encoded.clone())
            .await?;
        let answer = FoldedClaimOutcome::Committed { outcome, encoded };
        Ok(AdmittedRetirement::Answered(answer))
    }

    /// Prove the older admission of an operator and prepare its missing seal.
    // formal: blocked — Prove the stored admission before anything else is prepared for it. | MongoDB driver and async function | No choice here. The recovery refuses an unproved admission by its own rules. | retirement_admission::an_older_admission_is_completed_first
    pub async fn complete_operator_admission<S>(
        &self,
        session: &mut ClientSession,
        (parent, prefetch): Loaded,
        now_ms: i64,
        calls: &RetirementAdmissionCalls<S>,
    ) -> Result<PendingRetirement, ApplyError> {
        let RecoveredRetirement {
            previous,
            retiring_parent,
            deferred_parent,
            receipt,
        } = self
            .recover_operator_retirement(session, parent, &calls.recovery)
            .await?;
        Ok(PendingRetirement {
            previous,
            retiring_parent: Some(retiring_parent),
            deferred_parent: Some(deferred_parent),
            previous_status: SandboxStatus::Retiring,
            preceding_pause: None,
            preceding_replacement: None,
            receipt,
            now: (calls.time)(now_ms).map_err(ApplyError::Domain)?,
            prefetch,
        })
    }

    /// Move the lease past older debts, then keep the parent write for the seal or send it now.
    // formal: blocked — Take the final fence first, and let it choose when the parent is written. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_admission::rules::seal_fence and sandbox_transactions::retirement_admission::rules::replaced_predecessor. | retirement_admission::a_new_retirement_waits_for_its_seal
    async fn start_retirement<S>(
        &self,
        store: &S,
        session: &mut ClientSession,
        request: &RetireRequest<'_>,
        lease: ActiveOpLease,
        (mut parent, prefetch): Loaded,
        calls: &RetirementAdmissionCalls<S>,
    ) -> Result<PendingRetirement, ApplyError> {
        let admitted = lease.op_fence;
        let debts = (parent.lease.is_some(), prefetch.outbox_debts.as_slice());
        let lease = (calls.pass_older_debts)(store, session, request, lease, debts).await?;
        let (preceding_pause, preceding_replacement) = (calls.preceding)(&parent, &lease);
        let now = (calls.time)(request.now_ms).map_err(ApplyError::Domain)?;
        let receipt = RetirementReceipt {
            sandbox_id: request.sandbox_id.clone(),
            owner: request.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            accepted_at_ms: request.now_ms,
        };
        let mut fields = retiring_fields(&mut parent, &receipt, &now, &calls.recovery)?;
        let replaced = replaced_predecessor(parent.lease.as_ref(), admitted, lease.op_fence);
        if let Some(replaced) = replaced {
            fields.extend(replaced_fields(replaced, &receipt)?);
        }
        let mut encoded = encode(&lease)?;
        let stored = parent.lease.as_ref().map(|lease| lease.op_fence);
        let previous_status = parent.status;
        let (retiring_parent, deferred_parent) = match seal_fence(admitted, lease.op_fence, stored)
        {
            SealFence::Conflict => return Err(conflict()),
            SealFence::Overflow => return Err(corrupt("op_fence exceeds the BSON integer range")),
            SealFence::WithSeal { stored } => {
                let last = parent.row.get("last_seq").and_then(integer);
                let previous_seq = last.ok_or_else(|| corrupt("missing sandbox event sequence"))?;
                encoded.insert("op_fence", signed(lease.op_fence)?);
                let row = waiting_row(&parent.row, &receipt, encoded.clone());
                fields.insert("op_lease", encoded);
                let deferred = DeferredParentWrite {
                    owner: request.owner.clone(),
                    previous_status,
                    current_fence: stored,
                    admission_guard: Document::new(),
                    previous_seq,
                    set_fields: fields,
                    unset_fields: cleared_fields(),
                    retiring_sandbox: retiring_sandbox(parent.aggregate, lease, &now)?,
                };
                (Some(row), Some(deferred))
            }
            SealFence::BeforeChildren { stored } => {
                self.write_retiring_parent(session, &receipt, stored, encoded, fields)
                    .await?;
                (None, None)
            }
        };
        Ok(PendingRetirement {
            previous: parent.row,
            retiring_parent,
            deferred_parent,
            previous_status,
            preceding_pause,
            preceding_replacement,
            receipt,
            now,
            prefetch,
        })
    }

    /// Create and retirement serialize on the owner's row. The slot is released here, without
    /// charging it or waiting for the cleanup of the physical Home.
    // formal: blocked — Lock the owner's row first, then take the parent over at the fence of this lease. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_admission::rules::moved_fence_is_written. | retirement_admission::a_moved_fence_is_written_before_the_children
    async fn write_retiring_parent(
        &self,
        session: &mut ClientSession,
        receipt: &RetirementReceipt,
        stored: Option<u64>,
        lease: Document,
        fields: Document,
    ) -> Result<(), ApplyError> {
        self.lock_owner(session, &receipt.owner).await?;
        let mutation = doc! { "$set": fields, "$unset": cleared_fields() };
        let (rows, id) = (self.sandboxes(), receipt.sandbox_id.as_str());
        let outcome = preempt_with_known_fence(&rows, session, id, stored, lease, mutation).await?;
        if !moved_fence_is_written(outcome, receipt.op_fence) {
            return Err(conflict());
        }
        Ok(())
    }

    // formal: blocked — Raise the fence of the owner's row on the caller's session, and create a missing row. | MongoDB driver and async function | No choice here. The result of this write was never checked. | retirement_admission::a_moved_fence_is_written_before_the_children
    async fn lock_owner(
        &self,
        session: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<(), ApplyError> {
        self.sandbox_admissions()
            .update_one(doc! { "_id": owner.as_str() }, owner_lock())
            .upsert(true)
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        Ok(())
    }
}

/// The fields of the parent that every admitted retirement changes.
// formal: blocked — Set the new status, keep a Home that Create had not bound yet, release the owner's slot and stop the work of the row. | BSON and Serde encoders | No choice here. The owners of the Home and of the slot decide in their own steps, the Home first. | retirement_admission::an_unbound_home_stays_with_the_retired_sandbox
fn retiring_fields(
    parent: &mut RetirementParent,
    receipt: &RetirementReceipt,
    now: &str,
    calls: &OperatorRecoveryCalls,
) -> Result<Document, ApplyError> {
    let mut fields = retirement_status_fields(parent.revision, SandboxStatus::Retiring, now)?;
    // Adoption can finish before Create binds its Home. Preserve the same
    // validated receipt in both the parent write and the returned aggregate.
    let unbound = (calls.unbound_home)(&parent.row, &parent.aggregate);
    if let Some(home) = unbound.map_err(ApplyError::Domain)? {
        fields.insert("record.lifecycle.home", encode(&home)?);
        parent.aggregate.lifecycle.home = Some(Box::new(home));
    }
    fields.extend(doc! {
        "owner_slot_released": true,
        "shard_id": i32::from(sandbox_shard_id(receipt.sandbox_id.as_str())),
        "work_pending": false,
        "work_ready_at": now,
        "work_lease_expires_at": Bson::Null,
        "record.work.ready_at": now,
        "record.work.attempts": 0,
    });
    let release = (calls.slot_release_origin)(&parent.row, receipt)?;
    fields.insert(SLOT_RELEASE_ORIGIN, release);
    Ok(fields)
}

// formal: no decision — Name the replaced lease and the lease that replaces it.
fn replaced_fields(
    replaced: &ActiveOpLease,
    receipt: &RetirementReceipt,
) -> Result<Document, ApplyError> {
    Ok(doc! {
        "retirement_preemption.predecessor_op_id": &replaced.op_id,
        "retirement_preemption.predecessor_write_fence": signed(replaced.op_fence)?,
        "retirement_preemption.retire_op_id": &receipt.op_id,
        "retirement_preemption.retire_fence": signed(receipt.op_fence)?,
    })
}

// formal: no decision — List the fields of an unfinished operation, which a retirement removes.
fn cleared_fields() -> Document {
    doc! {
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
    }
}

// formal: no decision — Copy the identity, the lease and the older preemption that the inventory reads.
fn waiting_row(previous: &Document, receipt: &RetirementReceipt, lease: Document) -> Document {
    let mut row = doc! {
        "_id": receipt.sandbox_id.as_str(),
        "owner": receipt.owner.as_str(),
        "status": SandboxStatus::Retiring.as_str(),
        "owner_slot_released": true,
        "op_lease": lease,
    };
    if let Some(preemption) = previous.get("retirement_preemption") {
        row.insert("retirement_preemption", preemption.clone());
    }
    row
}

/// The Sandbox as the parent write leaves it.
#[doc(hidden)]
// formal: core — Advance the revision once, clear the unfinished operation and validate the whole Sandbox. | Layer 2 Sandbox | A revision that cannot advance is refused. | sandbox_transactions::retirement_seal::rules::retirement_aggregate_revision
pub fn retiring_sandbox(
    mut sandbox: Sandbox,
    lease: ActiveOpLease,
    now: &str,
) -> Result<Sandbox, ApplyError> {
    sandbox.status = SandboxStatus::Retiring;
    sandbox.revision = retirement_aggregate_revision(sandbox.revision)
        .ok_or_else(|| corrupt("retirement revision overflow"))?;
    sandbox.updated_at = now.to_owned();
    sandbox.failure = None;
    sandbox.work.ready_at = now.to_owned();
    sandbox.work.attempts = 0;
    sandbox.work.lease = None;
    sandbox.work.retirement_credential_recovery = None;
    sandbox.lifecycle.pending_followup_update = None;
    sandbox.lifecycle.rollback_image = None;
    sandbox.lifecycle.runtime_provision = None;
    sandbox.lifecycle.home_recovery = None;
    sandbox.lifecycle.paused_notice = None;
    sandbox.lifecycle.owner_slot_released = true;
    sandbox.lifecycle.settled_rollback_update = false;
    sandbox.hydrate_operation_lease(Some(lease));
    sandbox
        .validate()
        .map_err(|error| corrupt(format!("stored sandbox is invalid: {error}")))?;
    Ok(sandbox)
}
