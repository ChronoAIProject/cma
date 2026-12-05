use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::telemetry::work::lifecycle::{Transaction, TransactionOutcome, TransactionPhase};
use cma_am_mongo_primitives::guarded::{
    check_fence, preempt_with_fence, FenceCheck, PreemptionOutcome,
};
use mongodb::bson;

use super::super::atomic_retire::guard_error;
use super::super::sandbox_save::operation_phase::{
    abort_attempt, finish_readback, unavailable, MongoSandboxPhases,
};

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
        let incumbent = member == ctx.lease.owner_member;
        if member.is_empty()
            || (incumbent && epoch != ctx.owner_epoch)
            || (!incumbent && epoch <= ctx.owner_epoch)
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "expired operation claim has invalid custody",
            ));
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
                .claim_expired_in_session(ctx, member, epoch, now, &mut session)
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

    async fn claim_expired_in_session(
        &self,
        previous: &OperationContext,
        member: &str,
        epoch: u64,
        now: i64,
        session: &mut mongodb::ClientSession,
    ) -> Result<Confirmed<OperationContext>, ApplyError> {
        let collection = &self.store.sandboxes;
        match check_fence(
            collection,
            session,
            previous.resource_id(),
            previous.lease.op_fence,
        )
        .await
        .map_err(guard_error)?
        {
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            FenceCheck::Current => {}
        }
        let mut filter = self
            .filters(previous, previous.lease.phase, false)
            .map_err(ApplyError::Domain)?;
        filter.insert(
            "op_lease.lease_until_ms",
            doc! {
                "$eq": previous.lease.lease_until_ms, "$lte": now
            },
        );
        filter.insert(
            "$or",
            vec![
                doc! { "op_retry_at_ms": null },
                doc! { "op_retry_at_ms": { "$lte": now } },
            ],
        );
        let Some(row) = collection
            .find_one(filter)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let mut successor = previous.clone();
        successor.lease = if member == previous.lease.owner_member {
            previous.lease.reacquire_expired(now)
        } else {
            previous.lease.take_over(member.to_owned(), now)
        }
        .ok_or(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
            "expired operation lease cannot advance",
        )))?;
        successor.owner_epoch = if previous.owner_epoch == 0 {
            // A new member does not turn missing Mongo provenance into an epoch.
            0
        } else if member == previous.lease.owner_member {
            epoch
        } else {
            crate::store::receiver_incarnation::epoch_after_reservations(&row, epoch)
                .map_err(ApplyError::Domain)?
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
        match preempt_with_fence(
            collection,
            session,
            previous.resource_id(),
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
