use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, RollbackCause,
};
use crate::telemetry::work::lifecycle::{Transaction, TransactionOutcome, TransactionPhase};
use cma_am_mongo_primitives::guarded::{
    check_fence, preempt_with_known_fence, FenceCheck, PreemptionOutcome,
};
use cma_core_store::sandbox_storage::operation_claim::{
    operation_claim_admission, operation_claim_read, operation_claim_successor, ClaimAdmission,
    ClaimEpoch, ClaimLeaseRead, ClaimPolicy,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::{self, Bson, Document};
use mongodb::options::{ReadConcern, ReadPreference, WriteConcern};

use super::super::atomic_retire::guard_error;
use super::super::sandbox_save::operation_phase::{
    abort_attempt, finish_readback, unavailable, MongoSandboxPhases, PhaseWrite,
};

mod takeover_guards;
pub(crate) use takeover_guards::LostIssuance;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnedLeaseRenewal {
    Renewed(Box<OperationContext>),
    AtDeadline,
    Mismatch,
}

impl MongoSandboxPhases<'_> {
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
    pub(crate) async fn claim_expired_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        self.claim_operation_with_policy(ctx, member, epoch, ClaimPolicy::Expired)
            .await
    }

    /// Take over an in-flight operation immediately when the predecessor AM
    /// incarnation is durably proved terminated under the same Pod UID.
    pub(crate) async fn claim_terminated_owner_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        self.claim_operation_with_policy(ctx, member, epoch, ClaimPolicy::TerminatedOwner)
            .await
    }

    /// Claim an operation admitted without a live member owner (for example,
    /// queued-command revival or runtime-loss recovery) immediately instead of
    /// waiting out the initial lease window.
    pub(crate) async fn claim_unclaimed_operation(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        self.claim_operation_with_policy(ctx, member, epoch, ClaimPolicy::Unclaimed)
            .await
    }

    pub(crate) async fn is_member_terminated(
        &self,
        member_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        if member_id.is_empty() {
            return Ok(false);
        }
        let members = self
            .store
            .client
            .database(&self.store.sandboxes.namespace().db)
            .collection::<Document>(crate::store::agent_ownership::MEMBERS);
        let row = members
            .find_one(doc! {
                "_id": member_id,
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

    /// Extend the local owner's still-live operation lease without bumping fence
    /// or epoch, and accept readback ONLY for the exact same operation, member,
    /// epoch, write fence, and phase with the proved renewal.
    pub(crate) async fn renew_owned_operation_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<OwnedLeaseRenewal, SandboxStoreError> {
        let now = self.server_time_ms().await?;
        let Some(mut renewed) = ctx.lease.renew(now) else {
            return Ok(OwnedLeaseRenewal::Mismatch);
        };
        if ctx.lease.phase == OpExecPhase::Executing {
            renewed.lease_until_ms = renewed.lease_until_ms.min(ctx.lease.deadline_at_ms);
        }
        if renewed.lease_until_ms <= ctx.lease.lease_until_ms {
            return Ok(OwnedLeaseRenewal::AtDeadline);
        }
        let mut filter = self.filters(ctx, ctx.lease.phase, true)?;
        filter.insert("op_lease.lease_until_ms", ctx.lease.lease_until_ms);
        let updated = self
            .store
            .sandboxes
            .update_one(
                filter,
                doc! { "$set": { "op_lease.lease_until_ms": renewed.lease_until_ms } },
            )
            .write_concern(WriteConcern::majority())
            .await
            .map_err(unavailable)?;
        if updated.matched_count != 1 {
            return Ok(OwnedLeaseRenewal::Mismatch);
        }
        let shard = layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str());
        let Some(readback) = self
            .store
            .read_admitted_sandbox_operation(&ctx.sandbox_id, shard)
            .await?
        else {
            return Ok(OwnedLeaseRenewal::Mismatch);
        };
        let mut expected = ctx.clone();
        expected.lease.lease_until_ms = readback.lease.lease_until_ms;
        if readback != expected || readback.lease.lease_until_ms < renewed.lease_until_ms {
            return Ok(OwnedLeaseRenewal::Mismatch);
        }
        Ok(OwnedLeaseRenewal::Renewed(Box::new(readback)))
    }

    /// Expire the local member's still-live operation lease after placement
    /// loss once local effects and lease tracking have stopped, so the new
    /// shard owner can take over immediately without waiting out the lease.
    pub(crate) async fn release_displaced_operation_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        if !matches!(&ctx.resource, OperationResource::Sandbox) || ctx.lease.owner_member.is_empty()
        {
            return Ok(false);
        }
        let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
        let op_kind = bson::serialize_to_bson(&ctx.lease.op_kind)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let phases = match ctx.lease.phase {
            OpExecPhase::Executing => vec!["executing", "fencing_rollback"],
            OpExecPhase::FencingRollback => vec!["fencing_rollback"],
        };
        let filter = doc! {
            "_id": ctx.sandbox_id.as_str(),
            "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str())),
            "status": self.status,
            "op_lease.op_id": &ctx.lease.op_id,
            "op_lease.op_kind": op_kind,
            "op_lease.op_fence": fence,
            "op_lease.owner_member": &ctx.lease.owner_member,
            "op_lease.deadline_at_ms": ctx.lease.deadline_at_ms,
            "op_lease.phase": { "$in": phases },
            "$expr": { "$and": [
                { "$in": [{ "$type": "$op_lease.lease_until_ms" }, ["int", "long"]] },
                { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
            ] },
        };
        let updated = self
            .store
            .sandboxes
            .update_one(
                filter,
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
        Ok(updated.matched_count == 1)
    }

    /// Atomically enter `FencingRollback` when this Create's one credential
    /// dispatch is reserved in `sandbox_credential_issuance` as `Unknown` with no
    /// accepted credential material: an unresolved mint secret can never be
    /// recovered and the request is never sent twice. If acceptance won the
    /// race, Executing stays intact so the next attempt replays it.
    pub(crate) async fn mark_lost_create_issuance_rollback(
        &self,
        ctx: &OperationContext,
        lost: LostIssuance,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        let admitted = match lost {
            LostIssuance::Predecessor => {
                ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox
                    && ctx.lease.op_fence > ctx.lease.originating_fence()
            }
            LostIssuance::Settled => matches!(
                ctx.lease.op_kind,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            ),
        };
        if !admitted || ctx.lease.phase != OpExecPhase::Executing {
            return Ok(Confirmed::Superseded);
        }
        match self
            .run_phase_write(ctx, TransactionPhase::Rollback, |phases, ctx, session| {
                Box::pin(phases.apply_lost_create_issuance_rollback(ctx, session, lost))
            })
            .await?
        {
            PhaseWrite::Known(result) => Ok(match result {
                Confirmed::Applied(marker) => Confirmed::Applied(marker.cause),
                Confirmed::Replayed(marker) => Confirmed::Replayed(marker.cause),
                Confirmed::StaleFence => Confirmed::StaleFence,
                Confirmed::Superseded => Confirmed::Superseded,
            }),
            PhaseWrite::Unknown {
                session,
                error,
                applied,
                measurement,
            } => {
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
                finish_readback(measurement, result)
            }
        }
    }

    // formal: open — The claim admission rule fixes refusal order before the MongoDB transaction. The retry and readback choices still need linked checks.
    async fn claim_operation_with_policy(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
        policy: ClaimPolicy,
    ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
        match operation_claim_admission(
            policy,
            &ctx.lease.owner_member,
            ctx.owner_epoch,
            member,
            epoch,
        ) {
            ClaimAdmission::Superseded => return Ok(Confirmed::Superseded),
            ClaimAdmission::InvalidCustody => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "expired operation claim has invalid custody",
                ));
            }
            ClaimAdmission::Proceed => {}
        }
        let mut last_error = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let now = self.server_time_ms().await?;
            let mut session = self
                .store
                .client
                .start_session()
                .await
                .map_err(unavailable)?;
            let measurement = Transaction::begin(ctx.lease.op_kind, TransactionPhase::Admission);
            if let Err(error) = start_transaction(&mut session).await {
                measurement.finish(if is_transient(&error) {
                    TransactionOutcome::Aborted
                } else {
                    TransactionOutcome::Unconfirmed
                });
                return Err(unavailable(error));
            }
            let successor = match self
                .claim_in_session(ctx, member, epoch, now, policy, &mut session)
                .await
            {
                Ok(Confirmed::Applied(successor)) => successor,
                Ok(refusal) => {
                    abort_attempt(&mut session, Some(measurement), TransactionOutcome::Refused)
                        .await
                        .map_err(unavailable)?;
                    return Ok(refusal);
                }
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    let _ =
                        abort_attempt(&mut session, Some(measurement), TransactionOutcome::Aborted)
                            .await;
                    last_error = Some(error);
                    continue;
                }
                Err(error) => {
                    let _ = abort_attempt(
                        &mut session,
                        Some(measurement),
                        TransactionOutcome::Unconfirmed,
                    )
                    .await;
                    return Err(match error {
                        ApplyError::Domain(error) => error,
                        ApplyError::Driver(error) => unavailable(error),
                    });
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    measurement.finish(TransactionOutcome::Committed);
                    return Ok(Confirmed::Applied(successor));
                }
                CommitOutcome::Unknown(error) => {
                    let result = async {
                        let filter = self.filters(&successor, successor.lease.phase, true)?;
                        self.store
                            .read_sandbox_operation_commit(&session, filter, error)
                            .await?;
                        Ok(Confirmed::Replayed(successor))
                    }
                    .await;
                    return finish_readback(measurement, result);
                }
                CommitOutcome::Retry(error) => {
                    measurement.finish(TransactionOutcome::Aborted);
                    last_error = Some(error);
                }
                CommitOutcome::Failed(error) => {
                    measurement.finish(TransactionOutcome::Unconfirmed);
                    return Err(unavailable(error));
                }
            }
        }
        Err(unavailable(
            last_error.expect("each failed claim attempt records its error"),
        ))
    }

    // formal: open — Apply the claim read and successor plans in the guarded MongoDB session. The write acknowledgement still needs linked checks.
    async fn claim_in_session(
        &self,
        previous: &OperationContext,
        member: &str,
        epoch: u64,
        now: i64,
        policy: ClaimPolicy,
        session: &mut mongodb::ClientSession,
    ) -> Result<Confirmed<OperationContext>, ApplyError> {
        let collection = &self.store.sandboxes;
        let read = operation_claim_read(
            policy,
            &previous.lease.owner_member,
            previous.lease.phase,
            previous.lease.lease_until_ms,
            now,
        );
        if let Some(terminated_member) = read.terminated_member {
            let members = self
                .store
                .client
                .database(&self.store.sandboxes.namespace().db)
                .collection::<Document>(crate::store::agent_ownership::MEMBERS);
            let mut termination = crate::store::agent_ownership::terminated_incarnation_filter();
            termination.insert("_id", terminated_member);
            let dead = members
                .find_one(termination)
                .projection(doc! { "_id": 1 })
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if dead.is_none() {
                return Ok(Confirmed::Superseded);
            }
        }
        let mut filter = self
            .filters(previous, read.phase, read.require_live_lease)
            .map_err(ApplyError::Domain)?;
        let expiry = match read.lease {
            ClaimLeaseRead::Expired { observed, at_most } => {
                Bson::Document(doc! { "$eq": observed, "$lte": at_most })
            }
            ClaimLeaseRead::Exact(observed) => Bson::Int64(observed),
        };
        filter.insert("op_lease.lease_until_ms", expiry);
        filter.insert(
            "$or",
            vec![
                doc! { "op_retry_at_ms": null },
                doc! { "op_retry_at_ms": { "$lte": read.retry_due_at } },
            ],
        );
        let Some(row) = collection
            .find_one(filter)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(
                match check_fence(
                    collection,
                    session,
                    previous.resource_id(),
                    previous.lease.op_fence,
                )
                .await
                .map_err(guard_error)?
                {
                    FenceCheck::StaleFence => Confirmed::StaleFence,
                    FenceCheck::Superseded | FenceCheck::Current => Confirmed::Superseded,
                },
            );
        };
        let custody = operation_claim_successor(
            &previous.lease.owner_member,
            previous.owner_epoch,
            member,
            epoch,
        );
        let mut successor = previous.clone();
        successor.lease = match custody.replacement {
            Some(member) => previous.lease.take_over(member.to_owned(), now),
            None => previous.lease.reacquire_expired(now),
        }
        .ok_or(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
            "expired operation lease cannot advance",
        )))?;
        successor.owner_epoch = match custody.epoch {
            ClaimEpoch::Exact(epoch) => epoch,
            ClaimEpoch::AfterReservations(epoch) => {
                crate::store::receiver_incarnation::epoch_after_reservations(&row, epoch)
                    .map_err(ApplyError::Domain)?
            }
        };
        let lease = bson::serialize_to_document(&successor.lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let owner_epoch = if successor.owner_epoch == 0 {
            bson::Bson::Null
        } else {
            bson::Bson::Int64(
                signed(successor.owner_epoch, "owner_epoch")
                    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
            )
        };
        // The phase filter just read this exact fence in the same snapshot.
        match preempt_with_known_fence(
            collection,
            session,
            previous.resource_id(),
            Some(previous.lease.op_fence),
            lease,
            doc! { "$set": {
                "owner_epoch": owner_epoch,
            } },
        )
        .await
        .map_err(guard_error)?
        {
            PreemptionOutcome::Applied { fence } if fence == successor.lease.op_fence => {
                Ok(Confirmed::Applied(successor))
            }
            PreemptionOutcome::Applied { .. } => {
                Err(ApplyError::Domain(SandboxStoreError::Conflict))
            }
            PreemptionOutcome::StaleFence => Ok(Confirmed::StaleFence),
            PreemptionOutcome::Superseded => Ok(Confirmed::Superseded),
        }
    }
}
