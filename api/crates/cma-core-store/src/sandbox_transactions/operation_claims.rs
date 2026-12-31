//! Claim, renew and release one held Sandbox operation.

use super::operation_claim_rules::{
    claim_custody_admitted, claim_cutoff, claim_death_witnessed, claim_next, claim_policy_admits,
    claim_termination, claimed_epoch, claimed_fence, confirmed_renewal, lease_claim,
    lease_release_admitted, lost_issuance_admitted, named_member, released_phases, renewed_until,
    ClaimPolicy, LeaseClaim, OtherFence,
};
use super::operation_phase::{
    marker_readback, recorded_cause, value, MeasuredPhase, RollbackMarker, SandboxPhases,
};
use super::operation_phase_rules::{marker_cause, missing_claim};
use super::phase_write::{
    abort_attempt, finish_readback, observe_commit, observe_write, store_error, unavailable,
    PhaseWrite, TransactionMeasurement as _,
};
use super::phase_write_rules::{phase_outcome, PhaseNext, PhaseResult};
use super::receiver_incarnation::{read_epoch, ReceiverStore};
use super::receiver_incarnation_rules::{expected_receiver_epoch, EpochOutOfRange};
use super::ApplyError;
use crate::guarded::{check_fence, preempt_with_known_fence};
use crate::sandbox_storage::receiver_incarnation_readback::epoch_after_reservations;
use crate::sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts;
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;
use cma_kit_mongo::{signed, transactions::is_transient};
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::{ReadConcern, ReadPreference, WriteConcern};
use mongodb::{ClientSession, Collection};

pub use super::operation_claim_rules::LostIssuance;

/// The member and credential records that a claim needs beside its Sandbox.
pub trait ClaimStore: ReceiverStore {
    /// The collection of the member rows.
    const MEMBERS: &'static str;

    /// The exact proof that the process of a member has ended.
    fn terminated_member() -> Document;

    /// Write the rollback marker when the stored records prove a lost dispatch.
    fn rollback_lost_issuance<'a>(
        phases: &'a SandboxPhases<'a, Self>,
        ctx: &'a OperationContext,
        session: &'a mut ClientSession,
        lost: LostIssuance,
    ) -> BoxFuture<'a, Result<Confirmed<RollbackMarker>, ApplyError>>;
}

/// The answer to one lease renewal of its own holder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnedLeaseRenewal {
    Renewed(Box<OperationContext>),
    AtDeadline,
    Mismatch,
}

/// Who claims the operation, under which epoch and why.
#[derive(Clone, Copy)]
struct Claim<'a> {
    member: &'a str,
    epoch: u64,
    policy: ClaimPolicy,
}

/// One claim transaction that has ended.
enum ClaimAttempt {
    Answered(Confirmed<OperationContext>),
    Aborted(mongodb::error::Error),
}

impl CoreStore {
    // formal: blocked — Read the clock of the database. | MongoDB driver | No choice here. | image_update_recovery::an_unanswered_return_is_unavailable
    pub async fn server_time_ms(&self) -> Result<i64, SandboxStoreError> {
        Ok(self
            .database()
            .client()
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .map_err(unavailable)?
            .get_datetime("localTime")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
            .timestamp_millis())
    }
}

impl<S: ClaimStore> SandboxPhases<'_, S> {
    // formal: blocked — Read the clock of the database. | MongoDB driver | No choice here. | sandbox_operation_claims::a_claim_without_custody_is_refused
    pub async fn server_time_ms(&self) -> Result<i64, SandboxStoreError> {
        self.store.core().server_time_ms().await
    }

    /// Reclaim an expired operation after the acquire path confirms membership
    /// and placement. Commit the successor before challenging its receiver.
    // formal: blocked — Claim by reason of expiry. | Async transaction | No choice here. Decided by sandbox_transactions::operation_claim_rules::claim_policy_admits. | sandbox_operation_claims::a_claim_without_custody_is_refused
    pub async fn claim_expired_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        self.claim_operation(
            ctx,
            Claim {
                member,
                epoch,
                policy: ClaimPolicy::Expired,
            },
        )
        .await
    }

    /// Take over an in-flight operation immediately when the predecessor AM
    /// incarnation is durably proved terminated under the same Pod UID.
    // formal: blocked — Claim by reason of the holder's death. | Async transaction | No choice here. Decided by sandbox_transactions::operation_claim_rules::claim_policy_admits. | sandbox_operation_claims::a_claim_without_custody_is_refused
    pub async fn claim_terminated_owner_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        self.claim_operation(
            ctx,
            Claim {
                member,
                epoch,
                policy: ClaimPolicy::TerminatedOwner,
            },
        )
        .await
    }

    /// Claim an operation admitted without a live member owner (for example,
    /// queued-command revival or runtime-loss recovery) immediately instead of
    /// waiting out the initial lease window.
    // formal: blocked — Claim an operation that no member holds. | Async transaction | No choice here. Decided by sandbox_transactions::operation_claim_rules::claim_policy_admits. | sandbox_operation_claims::a_claim_without_custody_is_refused
    pub async fn claim_unclaimed_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        self.claim_operation(
            ctx,
            Claim {
                member,
                epoch,
                policy: ClaimPolicy::Unclaimed,
            },
        )
        .await
    }

    // formal: core — Read the exact termination of one named member. | MongoDB driver | The filter holds every condition. | sandbox_transactions::operation_claim_rules::named_member
    pub async fn is_member_terminated(&self, member_id: &str) -> Result<bool, SandboxStoreError> {
        let Some(member) = named_member(member_id) else {
            return Ok(false);
        };
        let row = self
            .members()
            .find_one(doc! {
                "_id": member,
                "terminated_by_incarnation": { "$type": "string", "$ne": "" },
                "$expr": { "$lte": ["$expires_at", "$$NOW"] },
            })
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        Ok(row.is_some())
    }

    // formal: blocked — Name the collection of the member rows. | MongoDB driver | No choice here. | sandbox_operation_claims::an_unnamed_member_reads_no_row
    fn members(&self) -> Collection<Document> {
        self.store.core().database().collection(S::MEMBERS)
    }

    /// Extend the local owner's still-live operation lease without bumping fence
    /// or epoch, and accept readback ONLY for the exact same operation, member,
    /// epoch, write fence, and phase with the proved renewal.
    // formal: core — Extend the held lease within its deadline and confirm it by the stored operation. | MongoDB driver and BSON | confirmed_renewal compares the operation that was read back. | sandbox_transactions::operation_claim_rules::renewed_until
    pub async fn renew_owned_operation_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<OwnedLeaseRenewal, SandboxStoreError> {
        let held = &ctx.lease;
        let now = self.server_time_ms().await?;
        let Some(renewed) = held.renew(now) else {
            return Ok(OwnedLeaseRenewal::Mismatch);
        };
        let Some(until) = renewed_until(
            held.phase,
            renewed.lease_until_ms,
            held.lease_until_ms,
            held.deadline_at_ms,
        ) else {
            return Ok(OwnedLeaseRenewal::AtDeadline);
        };
        let mut filter = self.filters(ctx, held.phase, true)?;
        filter.insert("op_lease.lease_until_ms", held.lease_until_ms);
        let core = self.store.core();
        let updated = core
            .sandboxes()
            .update_one(
                filter,
                doc! { "$set": { "op_lease.lease_until_ms": until } },
            )
            .write_concern(WriteConcern::majority())
            .await
            .map_err(unavailable)?;
        if !cas_matched_one(updated.matched_count) {
            return Ok(OwnedLeaseRenewal::Mismatch);
        }
        let shard = layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str());
        let stored = core
            .read_admitted_sandbox_operation(
                &ctx.sandbox_id,
                shard,
                read_epoch,
                S::persisted_status,
            )
            .await?;
        Ok(owned_renewal(ctx, stored, until))
    }

    /// Expire the local member's still-live operation lease after placement
    /// loss once local effects and lease tracking have stopped, so the new
    /// shard owner can take over immediately without waiting out the lease.
    // formal: core — End only the live lease that this member still holds. | MongoDB driver | released_lease names every condition of the write. | sandbox_transactions::operation_claim_rules::lease_release_admitted
    pub async fn release_displaced_operation_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        if !lease_release_admitted(&ctx.resource, &ctx.lease.owner_member) {
            return Ok(false);
        }
        let updated = self
            .store
            .core()
            .sandboxes()
            .update_one(
                released_lease(self.status, ctx)?,
                vec![doc! { "$set": {
                    "op_lease.lease_until_ms": { "$max": [
                        1_i64,
                        { "$subtract": [{ "$toLong": "$$NOW" }, 1_000_i64] },
                    ] },
                } }],
            )
            .write_concern(WriteConcern::majority())
            .await
            .map_err(unavailable)?;
        Ok(cas_matched_one(updated.matched_count))
    }

    /// Atomically enter `FencingRollback` when this Create's one credential
    /// dispatch is reserved in `sandbox_credential_issuance` as `Unknown` with no
    /// accepted credential material: an unresolved mint secret can never be
    /// recovered and the request is never sent twice. If acceptance won the
    /// race, Executing stays intact so the next attempt replays it.
    // formal: core — Rule a dispatch lost only for an executing Create, then write or read back its marker. | MongoDB driver and async closure | The store compares the credential records inside the transaction. | sandbox_transactions::operation_claim_rules::lost_issuance_admitted
    pub async fn mark_lost_create_issuance_rollback(
        &self,
        ctx: &OperationContext,
        lost: LostIssuance,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        let lease = &ctx.lease;
        if !lost_issuance_admitted(
            lost,
            lease.op_kind,
            lease.phase,
            lease.op_fence,
            lease.originating_fence(),
        ) {
            return Ok(Confirmed::Superseded);
        }
        let written = self
            .store
            .core()
            .run_phase_write(
                self,
                ctx,
                || self.store.measure(lease.op_kind, MeasuredPhase::Rollback),
                |phases, ctx, session| S::rollback_lost_issuance(phases, ctx, session, lost),
            )
            .await?;
        match written {
            PhaseWrite::Known(marker) => Ok(marker_cause(marker)),
            PhaseWrite::Unknown {
                session,
                error,
                applied,
                measurement,
            } => {
                let result = async {
                    let phase = self.filters(ctx, OpExecPhase::FencingRollback, true)?;
                    let predicate = marker_readback(applied, phase)?;
                    let row = self
                        .store
                        .read_operation_commit(&session, predicate, error)
                        .await?;
                    Ok(Confirmed::Replayed(recorded_cause(&row)?))
                }
                .await;
                finish_readback(measurement, result)
            }
        }
    }

    // formal: core — Refuse a claim without a policy, then without custody, before any read. | Async transaction | Each attempt reads the clock again. Only an aborted one is repeated. | sandbox_transactions::operation_claim_rules::claim_custody_admitted
    async fn claim_operation(
        &self,
        ctx: &OperationContext,
        claim: Claim<'_>,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        let holder = &ctx.lease.owner_member;
        if !claim_policy_admits(claim.policy, holder, claim.member) {
            return Ok(Confirmed::Superseded);
        }
        if !claim_custody_admitted(holder, claim.member, ctx.owner_epoch, claim.epoch) {
            return Err(SandboxStoreError::InvalidTransaction(
                "expired operation claim has invalid custody",
            ));
        }
        let mut last_error = None;
        for attempt in retirement_receipt_attempts() {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            match self.claim_once(ctx, claim).await? {
                ClaimAttempt::Answered(answer) => return Ok(answer),
                ClaimAttempt::Aborted(error) => last_error = Some(error),
            }
        }
        Err(unavailable(
            last_error.expect("each failed claim attempt records its error"),
        ))
    }

    /// Run one claim transaction. A transaction that never started is not repeated.
    // formal: blocked — Start, claim and commit once. | MongoDB driver and clock | Decided by sandbox_transactions::phase_write_rules::write_result, sandbox_transactions::operation_claim_rules::claim_next and sandbox_transactions::phase_write_rules::phase_outcome. | sandbox_operation_claims::a_claim_that_never_started_is_not_repeated
    async fn claim_once(
        &self,
        ctx: &OperationContext,
        claim: Claim<'_>,
    ) -> Result<ClaimAttempt, SandboxStoreError> {
        let now = self.server_time_ms().await?;
        let client = self.store.core().database().client();
        let mut session = client.start_session().await.map_err(unavailable)?;
        let measurement = self
            .store
            .measure(ctx.lease.op_kind, MeasuredPhase::Admission);
        if let Err(error) = start_transaction(&mut session).await {
            let result = PhaseResult::StartFailed {
                transient: is_transient(&error),
            };
            measurement.finish(phase_outcome(result));
            return match claim_next(result) {
                PhaseNext::Retry => Ok(ClaimAttempt::Aborted(error)),
                _ => Err(unavailable(error)),
            };
        }
        let written = self.claim_in_session(ctx, claim, now, &mut session).await;
        let result = observe_write(&written);
        let outcome = phase_outcome(result);
        let successor = match (claim_next(result), written) {
            (PhaseNext::Commit, Ok(Confirmed::Applied(successor))) => successor,
            (PhaseNext::Retry, Err(ApplyError::Driver(error))) => {
                let _ = abort_attempt(&mut session, Some(measurement), outcome).await;
                return Ok(ClaimAttempt::Aborted(error));
            }
            (_, Ok(refusal)) => {
                abort_attempt(&mut session, Some(measurement), outcome)
                    .await
                    .map_err(unavailable)?;
                return Ok(ClaimAttempt::Answered(refusal));
            }
            (_, Err(error)) => {
                let _ = abort_attempt(&mut session, Some(measurement), outcome).await;
                return Err(store_error(error));
            }
        };
        let committed = commit_transaction(&mut session).await;
        let result = observe_commit(&committed);
        match (claim_next(result), committed) {
            (_, CommitOutcome::Committed) => {
                measurement.finish(phase_outcome(result));
                Ok(ClaimAttempt::Answered(Confirmed::Applied(successor)))
            }
            (PhaseNext::ReadBack, CommitOutcome::Unknown(error)) => {
                let result = async {
                    let filter = self.filters(&successor, successor.lease.phase, true)?;
                    self.store
                        .read_operation_commit(&session, filter, error)
                        .await?;
                    Ok(ClaimAttempt::Answered(Confirmed::Replayed(successor)))
                }
                .await;
                finish_readback(measurement, result)
            }
            (PhaseNext::Retry, CommitOutcome::Retry(error)) => {
                measurement.finish(phase_outcome(result));
                Ok(ClaimAttempt::Aborted(error))
            }
            (
                _,
                CommitOutcome::Unknown(error)
                | CommitOutcome::Retry(error)
                | CommitOutcome::Failed(error),
            ) => {
                measurement.finish(phase_outcome(result));
                Err(unavailable(error))
            }
        }
    }

    // formal: blocked — Prove the holder's end, read the exact held row and write its successor. | MongoDB driver and async trait | Decided by sandbox_transactions::operation_claim_rules::claim_termination, sandbox_transactions::operation_claim_rules::claim_death_witnessed, sandbox_transactions::operation_phase_rules::missing_claim and sandbox_transactions::operation_claim_rules::claimed_fence. | sandbox_operation_claims::only_a_death_claim_reads_the_member
    async fn claim_in_session(
        &self,
        previous: &OperationContext,
        claim: Claim<'_>,
        now: i64,
        session: &mut ClientSession,
    ) -> Result<Confirmed<OperationContext>, ApplyError> {
        let ended = match claim_termination(claim.policy, &previous.lease.owner_member) {
            Some(holder) => {
                let mut termination = S::terminated_member();
                termination.insert("_id", holder);
                self.members()
                    .find_one(termination)
                    .projection(doc! { "_id": 1 })
                    .session(&mut *session)
                    .await
                    .map_err(ApplyError::Driver)?
            }
            None => None,
        };
        if !claim_death_witnessed(claim.policy, ended) {
            return Ok(Confirmed::Superseded);
        }
        let sandboxes = self.store.core().sandboxes();
        let held = self
            .filters(previous, previous.lease.phase, false)
            .map_err(ApplyError::Domain)?;
        let claimable = claimable_row(held, claim.policy, previous.lease.lease_until_ms, now);
        let Some(row) = sandboxes
            .find_one(claimable)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            let fence = previous.lease.op_fence;
            let fence = check_fence(&sandboxes, session, previous.resource_id(), fence).await?;
            return Ok(missing_claim(fence));
        };
        let successor = claimed_operation::<S>(&row, previous, claim.member, claim.epoch, now)
            .map_err(ApplyError::Domain)?;
        let lease = bson::serialize_to_document(&successor.lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let owner_epoch = stored_owner_epoch(successor.owner_epoch).map_err(ApplyError::Domain)?;
        // The phase filter just read this exact fence in the same snapshot.
        let written = preempt_with_known_fence(
            &sandboxes,
            session,
            previous.resource_id(),
            Some(previous.lease.op_fence),
            lease,
            doc! { "$set": { "owner_epoch": owner_epoch } },
        )
        .await?;
        let fence = successor.lease.op_fence;
        claimed_fence(written, fence, successor)
            .map_err(|OtherFence| ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

// formal: core — Confirm a renewal only by the same operation with the renewed lease. | Clone of the operation | The expected operation differs from the held one only in the end of its lease. | sandbox_transactions::operation_claim_rules::confirmed_renewal
pub fn owned_renewal(
    ctx: &OperationContext,
    stored: Option<OperationContext>,
    until: i64,
) -> OwnedLeaseRenewal {
    let mut expected = ctx.clone();
    expected.lease.lease_until_ms = until;
    match confirmed_renewal(stored, &expected) {
        Some(renewed) => OwnedLeaseRenewal::Renewed(Box::new(renewed)),
        None => OwnedLeaseRenewal::Mismatch,
    }
}

// formal: core — Match the live lease of this member in the phases that it may give up. | BSON | Every other condition is a stored field of the lease. | sandbox_transactions::operation_claim_rules::released_phases
pub fn released_lease(status: &str, ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let lease = &ctx.lease;
    let fence = signed(lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
    let sandbox_id = ctx.sandbox_id.as_str();
    Ok(doc! {
        "_id": sandbox_id,
        "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox_id)),
        "status": status,
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_kind": value(&lease.op_kind)?,
        "op_lease.op_fence": fence,
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "op_lease.phase": { "$in": value(&released_phases(lease.phase))? },
        "$expr": { "$and": [
            { "$in": [{ "$type": "$op_lease.lease_until_ms" }, ["int", "long"]] },
            { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
        ] },
    })
}

// formal: core — Match the exact held lease, after its end when the claim waits for expiry, and no pending retry. | BSON | The phase filter names the operation and its fence. | sandbox_transactions::operation_claim_rules::claim_cutoff
pub fn claimable_row(
    mut held: Document,
    policy: ClaimPolicy,
    lease_until_ms: i64,
    now_ms: i64,
) -> Document {
    let lease = match claim_cutoff(policy, now_ms) {
        Some(cutoff) => doc! { "$eq": lease_until_ms, "$lte": cutoff }.into(),
        None => Bson::Int64(lease_until_ms),
    };
    held.insert("op_lease.lease_until_ms", lease);
    held.insert(
        "$or",
        vec![
            doc! { "op_retry_at_ms": null },
            doc! { "op_retry_at_ms": { "$lte": now_ms } },
        ],
    );
    held
}

// formal: core — Advance the lease and the owner epoch of the held operation. | String error text | The lease of Domain advances the fence. claimed_epoch reads the reservations of the row. | sandbox_transactions::operation_claim_rules::lease_claim
pub fn claimed_operation<S: ReceiverStore>(
    row: &Document,
    previous: &OperationContext,
    member: &str,
    epoch: u64,
    now: i64,
) -> Result<OperationContext, SandboxStoreError> {
    let held = &previous.lease;
    let holder = &held.owner_member;
    let lease = match lease_claim(holder, member) {
        LeaseClaim::Reacquire => held.reacquire_expired(now),
        LeaseClaim::TakeOver => held.take_over(member.to_owned(), now),
    }
    .ok_or(SandboxStoreError::InvalidTransaction(
        "expired operation lease cannot advance",
    ))?;
    // A new member does not turn missing Mongo provenance into an epoch.
    let owner_epoch = claimed_epoch(previous.owner_epoch, holder, member, epoch, |epoch| {
        epoch_after_reservations(row, epoch, &S::READBACK)
    })?;
    let mut successor = previous.clone();
    successor.lease = lease;
    successor.owner_epoch = owner_epoch;
    Ok(successor)
}

// formal: core — Store no epoch for an operation without an owner and refuse one outside the BSON range. | sandbox_transactions::receiver_incarnation_rules::expected_receiver_epoch
fn stored_owner_epoch(owner_epoch: u64) -> Result<Option<i64>, SandboxStoreError> {
    expected_receiver_epoch(owner_epoch).map_err(|EpochOutOfRange| {
        SandboxStoreError::Corrupt("owner_epoch exceeds the BSON integer range".into())
    })
}
