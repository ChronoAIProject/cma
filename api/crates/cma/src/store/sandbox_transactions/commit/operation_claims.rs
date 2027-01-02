use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, RollbackCause};
use crate::telemetry::work::lifecycle::{Transaction, TransactionOutcome, TransactionPhase};
use cma_am_mongo_primitives::guarded::{check_fence, preempt_with_known_fence};
use cma_core_store::operation_rules::displaced_lease_rules::ended_lease;
use cma_core_store::sandbox_transactions::operation_claim_rules::{
    claim_custody_admitted, claim_death_witnessed, claim_next, claim_policy_admits,
    claim_termination, claimed_epoch, claimed_fence, confirmed_renewal, lease_claim,
    lease_release_admitted, lost_issuance_admitted, ClaimPolicy, LeaseClaim, OtherFence,
};
use cma_core_store::sandbox_transactions::operation_phase_rules::missing_claim;
use cma_core_store::sandbox_transactions::operation_step_rules::{
    claim_run, claim_successor, claimable_lease, held_sandbox_lease, lost_dispatch_step,
    member_end, renewal_step, ClaimRun, LostDispatchStep, NoSuccessor, RenewalFacts, RenewalStep,
};
use cma_core_store::sandbox_transactions::phase_write_rules::{
    phase_outcome, write_result, MeasuredOutcome, PhaseNext, PhaseResult,
};
use cma_core_store::sandbox_transactions::receiver_incarnation_rules::{
    expected_receiver_epoch, EpochOutOfRange,
};
use cma_core_store::worktrees::rules::cas_matched_one;
use cma_operation_runner::receiver_claim_rules::LeaseRenewal;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use mongodb::bson::{self, Bson, Document};
use mongodb::options::{ReadConcern, ReadPreference, WriteConcern};

use super::super::atomic_retire::guard_error;
use super::super::sandbox_save::operation_phase::{
    abort_attempt, finish_readback, unavailable, value, MongoSandboxPhases, PhaseWrite,
};

mod takeover_guards;

pub(crate) use cma_core_store::sandbox_transactions::operation_claim_rules::LostIssuance;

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

/// The answer to one lease renewal of its own holder.
type OwnedLeaseRenewal = LeaseRenewal<Box<OperationContext>>;

impl MongoSandboxPhases<'_> {
    // formal: blocked — Read the clock of the database. | MongoDB driver | No choice here. | sandbox::worker_tests::work_authority_tests::b1_mongo_contracts::known_abort::expired_claim_retries_known_abort_once
    pub(crate) async fn server_time_ms(&self) -> Result<i64, SandboxStoreError> {
        Ok(self
            .store
            .client
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .map_err(unavailable)?
            .get_datetime("localTime")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
            .timestamp_millis())
    }

    /// Reclaim an expired operation after the acquire path confirms membership
    /// and placement. Commit the successor before challenging its receiver.
    // formal: blocked — Claim by reason of expiry. | Async transaction | No choice here. Decided by cma_core_store::sandbox_transactions::operation_claim_rules::claim_policy_admits. | store::retained_reopen::mongo_tests::retained_reopen_mongo_two_instances_preserve_receipt_and_old_reader_fields
    pub(crate) async fn claim_expired_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        let claim = Claim {
            member,
            epoch,
            policy: ClaimPolicy::Expired,
        };
        self.claim_operation(ctx, claim).await
    }

    /// Take over an in-flight operation immediately when the predecessor AM
    /// incarnation is durably proved terminated under the same Pod UID.
    // formal: blocked — Claim by reason of the end of the holder. | Async transaction | No choice here. Decided by cma_core_store::sandbox_transactions::operation_claim_rules::claim_policy_admits. | store::retained_reopen::mongo_tests::only_an_ended_or_absent_holder_gives_a_live_operation_away
    pub(crate) async fn claim_terminated_owner_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        let claim = Claim {
            member,
            epoch,
            policy: ClaimPolicy::TerminatedOwner,
        };
        self.claim_operation(ctx, claim).await
    }

    /// Claim an operation admitted without a live member owner (for example,
    /// queued-command revival or runtime-loss recovery) immediately instead of
    /// waiting out the initial lease window.
    // formal: blocked — Claim an operation that no member holds. | Async transaction | No choice here. Decided by cma_core_store::sandbox_transactions::operation_claim_rules::claim_policy_admits. | store::retained_reopen::mongo_tests::only_an_ended_or_absent_holder_gives_a_live_operation_away
    pub(crate) async fn claim_unclaimed_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        let claim = Claim {
            member,
            epoch,
            policy: ClaimPolicy::Unclaimed,
        };
        self.claim_operation(ctx, claim).await
    }

    // formal: blocked — Read the exact end of one named member. The server compares it with its own clock. | MongoDB driver | Decided by cma_core_store::sandbox_transactions::operation_step_rules::member_end. | store::retained_reopen::mongo_tests::only_an_ended_or_absent_holder_gives_a_live_operation_away
    pub(crate) async fn is_member_terminated(
        &self,
        member_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        let Some(end) = member_end(member_id) else {
            return Ok(false);
        };
        let row = members(self.store)
            .find_one(doc! {
                "_id": end.member,
                end.ended_by: { "$type": end.text_type, "$ne": "" },
                "$expr": { "$lte": [format!("${}", end.expired), "$$NOW"] },
            })
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        Ok(row.is_some())
    }

    /// Extend the local owner's still-live operation lease without bumping fence
    /// or epoch, and accept readback ONLY for the exact same operation, member,
    /// epoch, write fence, and phase with the proved renewal.
    // formal: blocked — Read the clock, write the later end once and read the operation back, in this order. | MongoDB driver | Decided by cma_core_store::sandbox_transactions::operation_step_rules::renewal_step, cma_core_store::worktrees::rules::cas_matched_one and cma_core_store::sandbox_transactions::operation_claim_rules::confirmed_renewal. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    pub(crate) async fn renew_owned_operation_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<OwnedLeaseRenewal, SandboxStoreError> {
        let held = &ctx.lease;
        let mut facts = RenewalFacts {
            phase: held.phase,
            held_ms: held.lease_until_ms,
            deadline_ms: held.deadline_at_ms,
            renewed_ms: None,
            written: None,
        };
        loop {
            match renewal_step(&facts) {
                RenewalStep::ReadTime => {
                    let now = self.server_time_ms().await?;
                    facts.renewed_ms = Some(held.renew(now).map(|renewed| renewed.lease_until_ms));
                }
                RenewalStep::Mismatch => return Ok(OwnedLeaseRenewal::Mismatch),
                RenewalStep::AtDeadline => return Ok(OwnedLeaseRenewal::AtDeadline),
                RenewalStep::Write(until) => {
                    let mut filter = self.filters(ctx, held.phase, true)?;
                    filter.insert("op_lease.lease_until_ms", held.lease_until_ms);
                    let updated = self
                        .store
                        .sandboxes
                        .update_one(
                            filter,
                            doc! { "$set": { "op_lease.lease_until_ms": until } },
                        )
                        .write_concern(WriteConcern::majority())
                        .await
                        .map_err(unavailable)?;
                    facts.written = Some(cas_matched_one(updated.matched_count));
                }
                RenewalStep::ReadBack(until) => {
                    let shard = layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str());
                    let stored = self
                        .store
                        .read_admitted_sandbox_operation(&ctx.sandbox_id, shard)
                        .await?;
                    return Ok(owned_renewal(ctx, stored, until));
                }
            }
        }
    }

    /// Expire the local member's still-live operation lease after placement
    /// loss once local effects and lease tracking have stopped, so the new
    /// shard owner can take over immediately without waiting out the lease.
    // formal: blocked — End only the live lease that this member still holds. The server compares every condition in one write. | MongoDB driver | Decided by cma_core_store::sandbox_transactions::operation_claim_rules::lease_release_admitted and cma_core_store::worktrees::rules::cas_matched_one. | store::retained_reopen::mongo_tests::retained_reopen_mongo_two_instances_preserve_receipt_and_old_reader_fields
    pub(crate) async fn release_displaced_operation_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        if !lease_release_admitted(&ctx.resource, &ctx.lease.owner_member) {
            return Ok(false);
        }
        let updated = self
            .store
            .sandboxes
            .update_one(released_lease(self.status, ctx)?, vec![ended()])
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
    // formal: blocked — Write the rollback marker of a lost dispatch, or read the same marker back after a commit without an answer. | MongoDB driver and async closure | Decided by cma_core_store::sandbox_transactions::operation_claim_rules::lost_issuance_admitted and cma_core_store::sandbox_transactions::operation_step_rules::lost_dispatch_step. The store compares the credential records inside the transaction. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::lost_dispatch::successor_ends_a_create_whose_predecessor_lost_the_result
    pub(crate) async fn mark_lost_create_issuance_rollback(
        &self,
        ctx: &OperationContext,
        lost: LostIssuance,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        let lease = &ctx.lease;
        let admitted = lost_issuance_admitted(
            lost,
            lease.op_kind,
            lease.phase,
            lease.op_fence,
            lease.originating_fence(),
        );
        let mut written = None;
        loop {
            match lost_dispatch_step(admitted, written.take()) {
                LostDispatchStep::Superseded => return Ok(Confirmed::Superseded),
                LostDispatchStep::Write => {
                    let write = self
                        .run_phase_write(ctx, TransactionPhase::Rollback, |phases, ctx, session| {
                            Box::pin(phases.apply_lost_create_issuance_rollback(ctx, session, lost))
                        })
                        .await?;
                    written = Some(match write {
                        PhaseWrite::Known(answer) => Ok(answer),
                        PhaseWrite::Unknown {
                            session,
                            error,
                            applied,
                            measurement,
                        } => Err((session, error, applied, measurement)),
                    });
                }
                LostDispatchStep::Answer(marker) => {
                    return Ok(match marker {
                        Confirmed::Applied(marker) => Confirmed::Applied(marker.cause),
                        Confirmed::Replayed(marker) => Confirmed::Replayed(marker.cause),
                        Confirmed::StaleFence => Confirmed::StaleFence,
                        Confirmed::Superseded => Confirmed::Superseded,
                    });
                }
                LostDispatchStep::ReadBack((session, error, applied, measurement)) => {
                    let result = async {
                        let predicate = applied.qualify(self.filters(
                            ctx,
                            OpExecPhase::FencingRollback,
                            true,
                        )?)?;
                        let row = self
                            .store
                            .read_sandbox_operation_commit(&session, predicate, error)
                            .await?;
                        Ok(Confirmed::Replayed(Self::cause(&row)?))
                    }
                    .await;
                    return finish_readback(measurement, result);
                }
            }
        }
    }

    // formal: blocked — Run the claim transactions one after another until one has its answer. | Async transaction | Decided by cma_core_store::sandbox_transactions::operation_claim_rules::claim_policy_admits, cma_core_store::sandbox_transactions::operation_claim_rules::claim_custody_admitted and cma_core_store::sandbox_transactions::operation_step_rules::claim_run. Each attempt reads the clock again. | sandbox::worker_tests::work_authority_tests::b1_mongo_contracts::known_abort::expired_claim_retries_known_abort_once
    async fn claim_operation(
        &self,
        ctx: &OperationContext,
        claim: Claim<'_>,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        let holder = &ctx.lease.owner_member;
        let policy = claim_policy_admits(claim.policy, holder, claim.member);
        let custody = claim_custody_admitted(holder, claim.member, ctx.owner_epoch, claim.epoch);
        let mut attempts = 0;
        let mut aborted = None;
        loop {
            match claim_run(policy, custody, attempts, aborted.take()) {
                ClaimRun::Superseded => return Ok(Confirmed::Superseded),
                ClaimRun::InvalidCustody => {
                    return Err(SandboxStoreError::InvalidTransaction(
                        "expired operation claim has invalid custody",
                    ));
                }
                ClaimRun::GiveUp(error) => return Err(unavailable(error)),
                ClaimRun::Attempt { repeated } => {
                    if repeated {
                        tokio::task::yield_now().await;
                    }
                    match self.claim_once(ctx, claim).await? {
                        ClaimAttempt::Answered(answer) => return Ok(answer),
                        ClaimAttempt::Aborted(error) => aborted = Some(error),
                    }
                    attempts += 1;
                }
            }
        }
    }

    /// Run one claim transaction. A transaction that never started is not repeated.
    // formal: blocked — Start, claim and commit once. | MongoDB driver and clock | Decided by cma_core_store::sandbox_transactions::phase_write_rules::write_result, cma_core_store::sandbox_transactions::operation_claim_rules::claim_next and cma_core_store::sandbox_transactions::phase_write_rules::phase_outcome. | sandbox::worker_tests::work_authority_tests::b1_mongo_contracts::known_abort::expired_claim_retries_known_abort_once
    async fn claim_once(
        &self,
        ctx: &OperationContext,
        claim: Claim<'_>,
    ) -> Result<ClaimAttempt, SandboxStoreError> {
        let now = self.server_time_ms().await?;
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(unavailable)?;
        let measurement = Transaction::begin(ctx.lease.op_kind, TransactionPhase::Admission);
        if let Err(error) = start_transaction(&mut session).await {
            let result = PhaseResult::StartFailed {
                transient: is_transient(&error),
            };
            measurement.finish(measured(phase_outcome(result)));
            return match claim_next(result) {
                PhaseNext::Retry => Ok(ClaimAttempt::Aborted(error)),
                _ => Err(unavailable(error)),
            };
        }
        let written = self.claim_in_session(ctx, claim, now, &mut session).await;
        let result = observe_write(&written);
        let outcome = measured(phase_outcome(result));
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
                return Err(match error {
                    ApplyError::Domain(error) => error,
                    ApplyError::Driver(error) => unavailable(error),
                });
            }
        };
        let committed = commit_transaction(&mut session).await;
        let result = observe_commit(&committed);
        let outcome = measured(phase_outcome(result));
        match (claim_next(result), committed) {
            (_, CommitOutcome::Committed) => {
                measurement.finish(outcome);
                Ok(ClaimAttempt::Answered(Confirmed::Applied(successor)))
            }
            (PhaseNext::ReadBack, CommitOutcome::Unknown(error)) => {
                let result = async {
                    let filter = self.filters(&successor, successor.lease.phase, true)?;
                    self.store
                        .read_sandbox_operation_commit(&session, filter, error)
                        .await?;
                    Ok(ClaimAttempt::Answered(Confirmed::Replayed(successor)))
                }
                .await;
                finish_readback(measurement, result)
            }
            (PhaseNext::Retry, CommitOutcome::Retry(error)) => {
                measurement.finish(outcome);
                Ok(ClaimAttempt::Aborted(error))
            }
            (
                _,
                CommitOutcome::Unknown(error)
                | CommitOutcome::Retry(error)
                | CommitOutcome::Failed(error),
            ) => {
                measurement.finish(outcome);
                Err(unavailable(error))
            }
        }
    }

    // formal: blocked — Read the end of the holder, then the exact held row, then write its successor. | MongoDB session | Decided by cma_core_store::sandbox_transactions::operation_claim_rules::claim_termination, cma_core_store::sandbox_transactions::operation_claim_rules::claim_death_witnessed, cma_core_store::sandbox_transactions::operation_phase_rules::missing_claim and cma_core_store::sandbox_transactions::operation_claim_rules::claimed_fence. | sandbox::worker_tests::work_authority_tests::b1_mongo_contracts::known_abort::expired_claim_retries_known_abort_once
    async fn claim_in_session(
        &self,
        previous: &OperationContext,
        claim: Claim<'_>,
        now: i64,
        session: &mut mongodb::ClientSession,
    ) -> Result<Confirmed<OperationContext>, ApplyError> {
        let ended = match claim_termination(claim.policy, &previous.lease.owner_member) {
            Some(holder) => {
                let mut termination =
                    crate::store::agent_ownership::terminated_incarnation_filter();
                termination.insert("_id", holder);
                members(self.store)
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
        let sandboxes = &self.store.sandboxes;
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
            let fence = check_fence(sandboxes, session, previous.resource_id(), fence)
                .await
                .map_err(guard_error)?;
            return Ok(missing_claim(fence));
        };
        let successor = claimed_operation(&row, previous, claim.member, claim.epoch, now)
            .map_err(ApplyError::Domain)?;
        let lease = bson::serialize_to_document(&successor.lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let owner_epoch = stored_owner_epoch(successor.owner_epoch).map_err(ApplyError::Domain)?;
        // The phase filter just read this exact fence in the same snapshot.
        let written = preempt_with_known_fence(
            sandboxes,
            session,
            previous.resource_id(),
            Some(previous.lease.op_fence),
            lease,
            doc! { "$set": { "owner_epoch": owner_epoch } },
        )
        .await
        .map_err(guard_error)?;
        let fence = successor.lease.op_fence;
        claimed_fence(written, fence, successor)
            .map_err(|OtherFence| ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

// formal: no decision — Name the collection of the member rows. | MongoDB driver | One constant name.
fn members(store: &MongoSandboxStore) -> mongodb::Collection<Document> {
    store
        .client
        .database(&store.sandboxes.namespace().db)
        .collection(crate::store::agent_ownership::MEMBERS)
}

// formal: no decision — Borrow the answer or the driver error of the write. | MongoDB driver | Decided by cma_core_store::sandbox_transactions::phase_write_rules::write_result.
fn observe_write<T>(written: &Result<Confirmed<T>, ApplyError>) -> PhaseResult {
    write_result(
        written.as_ref().map_err(driver_error),
        |error: &mongodb::error::Error| is_transient(error),
    )
}

// formal: core — Borrow the error of the driver. | MongoDB driver | One to one. A refusal of the store names no driver error. | cma_core_store::sandbox_transactions::phase_write_rules::write_result
fn driver_error(error: &ApplyError) -> Option<&mongodb::error::Error> {
    match error {
        ApplyError::Driver(error) => Some(error),
        ApplyError::Domain(_) => None,
    }
}

// formal: core — Name the result of the commit. | MongoDB driver | One to one, without a default. | cma_core_store::sandbox_transactions::operation_claim_rules::claim_next
fn observe_commit(committed: &CommitOutcome) -> PhaseResult {
    match committed {
        CommitOutcome::Committed => PhaseResult::Committed,
        CommitOutcome::Unknown(_) => PhaseResult::CommitUnknown,
        CommitOutcome::Retry(_) => PhaseResult::CommitAborted,
        CommitOutcome::Failed(_) => PhaseResult::CommitFailed,
    }
}

// formal: core — Give the measured outcome its telemetry name. | Telemetry | One to one, without a default. | cma_core_store::sandbox_transactions::phase_write_rules::phase_outcome
fn measured(outcome: MeasuredOutcome) -> TransactionOutcome {
    match outcome {
        MeasuredOutcome::Committed => TransactionOutcome::Committed,
        MeasuredOutcome::ConfirmedByReadback => TransactionOutcome::ConfirmedByReadback,
        MeasuredOutcome::Refused => TransactionOutcome::Refused,
        MeasuredOutcome::Aborted => TransactionOutcome::Aborted,
        MeasuredOutcome::Unconfirmed => TransactionOutcome::Unconfirmed,
    }
}

// formal: core — Confirm a renewal only by the same operation with the renewed lease. | Clone of the operation | The expected operation differs from the held one only in the end of its lease. | cma_core_store::sandbox_transactions::operation_claim_rules::confirmed_renewal
fn owned_renewal(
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

// formal: core — Render every condition of the live lease that the rule names. | BSON | Each condition compares one stored field. The server compares the end with its own clock. | cma_core_store::sandbox_transactions::operation_step_rules::held_sandbox_lease
fn released_lease(status: &str, ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
    let sandbox_id = ctx.sandbox_id.as_str();
    let shard = layer2_core::sandbox_shard_id(sandbox_id);
    let held = held_sandbox_lease(sandbox_id, shard, status, &ctx.lease.observe(), fence);
    let lease = held.lease;
    Ok(doc! {
        "_id": lease.row,
        "shard_id": i32::from(held.shard),
        "status": held.status,
        "op_lease.op_id": lease.operation,
        "op_lease.op_kind": value(&lease.kind)?,
        "op_lease.op_fence": lease.fence,
        "op_lease.owner_member": lease.owner,
        "op_lease.deadline_at_ms": lease.deadline_ms,
        "op_lease.phase": { "$in": value(&lease.phases)? },
        "$expr": { "$and": [
            { "$in": [{ "$type": "$op_lease.lease_until_ms" }, [lease.end_types.0, lease.end_types.1]] },
            { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
        ] },
    })
}

// formal: core — Set the end of the lease before the time of the server. | BSON | The server takes the later of the two times. | cma_core_store::operation_rules::displaced_lease_rules::ended_lease
fn ended() -> Document {
    let ended = ended_lease();
    doc! { "$set": { "op_lease.lease_until_ms": { "$max": [
        ended.first_ms,
        { "$subtract": [{ "$toLong": "$$NOW" }, ended.before_now_ms] },
    ] } } }
}

// formal: core — Match the exact held lease, after its end when the claim waits for expiry, and no pending retry. | BSON | The phase filter names the operation and its fence. | cma_core_store::sandbox_transactions::operation_step_rules::claimable_lease
fn claimable_row(
    mut held: Document,
    policy: ClaimPolicy,
    lease_until_ms: i64,
    now_ms: i64,
) -> Document {
    let claimable = claimable_lease(policy, lease_until_ms, now_ms);
    let lease = match claimable.ended_by_ms {
        Some(cutoff) => doc! { "$eq": claimable.until_ms, "$lte": cutoff }.into(),
        None => Bson::Int64(claimable.until_ms),
    };
    held.insert("op_lease.lease_until_ms", lease);
    held.insert(
        "$or",
        vec![
            doc! { claimable.retry_at: null },
            doc! { claimable.retry_at: { "$lte": claimable.retry_by_ms } },
        ],
    );
    held
}

// formal: core — Advance the lease and the owner epoch of the held operation. | String error text | The lease of Domain advances the fence. Also decided by cma_core_store::sandbox_transactions::operation_claim_rules::lease_claim and cma_core_store::sandbox_transactions::operation_claim_rules::claimed_epoch. | cma_core_store::sandbox_transactions::operation_step_rules::claim_successor
fn claimed_operation(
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
    };
    // A new member does not turn missing Mongo provenance into an epoch.
    let owner_epoch = claimed_epoch(previous.owner_epoch, holder, member, epoch, |epoch| {
        crate::store::receiver_incarnation::epoch_after_reservations(row, epoch)
    });
    let (lease, owner_epoch) = claim_successor(lease, owner_epoch).map_err(|none| match none {
        NoSuccessor::Lease => {
            SandboxStoreError::InvalidTransaction("expired operation lease cannot advance")
        }
        NoSuccessor::Epoch(error) => error,
    })?;
    let mut successor = previous.clone();
    successor.lease = lease;
    successor.owner_epoch = owner_epoch;
    Ok(successor)
}

// formal: core — Store no epoch for an operation without an owner and refuse one outside the BSON range. | BSON error text | The text names the field. | cma_core_store::sandbox_transactions::receiver_incarnation_rules::expected_receiver_epoch
fn stored_owner_epoch(owner_epoch: u64) -> Result<Option<i64>, SandboxStoreError> {
    expected_receiver_epoch(owner_epoch).map_err(|EpochOutOfRange| {
        SandboxStoreError::Corrupt("owner_epoch exceeds the BSON integer range".into())
    })
}
