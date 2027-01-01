//! Bound live billing intervals and initialize pre-metering Sandboxes safely.
use super::*;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, unsigned, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    side_write_with_generation, GuardedWriteError, TransitionOutcome,
};
use cma_usage::checkpoint_sweep::{
    checkpoint_attempt_plan, checkpoint_commit_plan, checkpoint_exhausted, checkpoint_step,
    CheckpointAbort, CheckpointAttempt, CheckpointAttemptPlan, CheckpointCommit,
    CheckpointCommitPlan, CheckpointConflicts, CheckpointFailure,
};
use futures_util::TryStreamExt;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, SandboxStatus};
use mongodb::bson::Bson;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UsageCheckpointAuthority {
    sandbox_id: String,
    owner: String,
    created_at: String,
    retired: bool,
    generation: Option<u64>,
    operation: Option<(String, u64)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UsageCheckpointOutcome {
    Recorded(Box<UsageEvent>),
    Unchanged,
    Superseded,
}

impl UsageCheckpointAuthority {
    fn projection() -> Document {
        doc! {
            "_id": 1, "owner": 1, "record.created_at": 1,
            "runtime_generation": 1, "op_lease": 1, "status": 1,
        }
    }

    pub(in crate::store) fn read(row: &Document) -> Result<Self, SandboxStoreError> {
        let generation = match row.get("runtime_generation") {
            Some(Bson::Int32(value)) => Some(i64::from(*value)),
            Some(Bson::Int64(value)) => Some(*value),
            None | Some(Bson::Null) => None,
            _ => {
                return Err(SandboxStoreError::Corrupt(
                    "invalid usage generation".into(),
                ))
            }
        };
        let generation = generation
            .map(|generation| unsigned(generation, "usage runtime generation"))
            .transpose()
            .map_err(SandboxStoreError::Corrupt)?;
        let operation = match row.get("op_lease") {
            None | Some(Bson::Null) => None,
            Some(value) => {
                let lease: ActiveOpLease = mongodb::bson::deserialize_from_bson(value.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                Some((lease.op_id, lease.op_fence))
            }
        };
        let invalid =
            |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
        Ok(Self {
            sandbox_id: row.get_str("_id").map_err(invalid)?.into(),
            owner: row.get_str("owner").map_err(invalid)?.into(),
            created_at: row
                .get_document("record")
                .and_then(|record| record.get_str("created_at"))
                .map_err(invalid)?
                .into(),
            retired: row.get_str("status").map_err(invalid)? == SandboxStatus::Retired.as_str(),
            generation,
            operation,
        })
    }
}

impl MongoSandboxStore {
    pub(crate) fn spawn_usage_meter(
        self: Arc<Self>,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(300));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = interval.tick() => {
                        // Cancellation drops an uncommitted transaction; no provider
                        // operation is performed by this worker.
                        tokio::select! {
                            _ = stop.changed() => break,
                            _ = self.checkpoint_and_report() => {}
                        }
                    }
                }
            }
        })
    }

    // formal: blocked — Report the async MongoDB sweep and its proved per-cause counts. | cma_usage::checkpoint_sweep::checkpoint_step
    async fn checkpoint_and_report(&self) {
        let mut conflicts = CheckpointConflicts::default();
        let result = self
            .checkpoint_usage(layer2_core::now_rfc3339, &mut conflicts)
            .await;
        if conflicts != CheckpointConflicts::default() {
            tracing::error!(
                attempts_exhausted = conflicts.attempts_exhausted,
                identity_mismatch = conflicts.identity_mismatch,
                state_write_miss = conflicts.state_write_miss,
                "sandbox usage checkpoint conflicts"
            );
        }
        if let Err(error) = result {
            tracing::error!(error = %error, "sandbox usage checkpoint failed");
        }
    }

    // formal: blocked — Advance the MongoDB page cursor only after the proved checkpoint decision permits it. | cma_usage::checkpoint_sweep::checkpoint_step
    pub(in crate::store) async fn checkpoint_usage(
        &self,
        mut observation_time: impl FnMut() -> String,
        conflicts: &mut CheckpointConflicts,
    ) -> Result<(), SandboxStoreError> {
        let mut after = String::new();
        loop {
            let mut cursor = self
                .sandboxes
                .find(doc! { "_id": { "$gt": &after } })
                .projection(UsageCheckpointAuthority::projection())
                .sort(doc! { "_id": 1 })
                .limit(100)
                .await
                .map_err(unavailable)?;
            let mut count = 0;
            while let Some(document) = cursor.try_next().await.map_err(unavailable)? {
                let at = observation_time();
                let authority = UsageCheckpointAuthority::read(&document)?;
                let result = self
                    .checkpoint_usage_detailed(&authority.sandbox_id, &at, false, &authority)
                    .await;
                checkpoint_step(conflicts, result.map(|_| ()))?;
                after = authority.sandbox_id;
                count += 1;
            }
            if count < 100 {
                return Ok(());
            }
            tokio::task::yield_now().await;
        }
    }

    #[cfg(test)]
    pub(crate) async fn checkpoint_usage_one(
        &self,
        id: &str,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        self.checkpoint_usage_observed(id, at, false).await
    }

    pub(crate) async fn checkpoint_usage_observed(
        &self,
        id: &str,
        at: &str,
        funded: bool,
    ) -> Result<(), SandboxStoreError> {
        let Some(row) = self
            .sandboxes
            .find_one(doc! {"_id": id})
            .projection(UsageCheckpointAuthority::projection())
            .await
            .map_err(unavailable)?
        else {
            return Ok(());
        };
        let authority = UsageCheckpointAuthority::read(&row)?;
        match self.checkpoint_usage_at(id, at, funded, &authority).await? {
            UsageCheckpointOutcome::Recorded(_) | UsageCheckpointOutcome::Unchanged => Ok(()),
            UsageCheckpointOutcome::Superseded => Err(SandboxStoreError::Conflict),
        }
    }

    /// Publish usage under a captured source and report only committed accounting.
    pub(crate) async fn checkpoint_usage_at(
        &self,
        id: &str,
        at: &str,
        funded: bool,
        authority: &UsageCheckpointAuthority,
    ) -> Result<UsageCheckpointOutcome, SandboxStoreError> {
        self.checkpoint_usage_detailed(id, at, funded, authority)
            .await
            .map_err(|error| match error {
                CheckpointFailure::Conflict(_) => SandboxStoreError::Conflict,
                CheckpointFailure::Stop(error) => error,
            })
    }

    // formal: blocked — mongodb::ClientSession supplies the asynchronous transaction outcomes consumed by checkpoint_attempt_plan, checkpoint_commit_plan and checkpoint_exhausted. | store::sandbox_mongo_integration_tests::sandbox_usage_tests::sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
    async fn checkpoint_usage_detailed(
        &self,
        id: &str,
        at: &str,
        funded: bool,
        authority: &UsageCheckpointAuthority,
    ) -> Result<UsageCheckpointOutcome, CheckpointFailure<SandboxStoreError>> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|error| CheckpointFailure::Stop(unavailable(error)))?;
            start_transaction(&mut session)
                .await
                .map_err(|error| CheckpointFailure::Stop(unavailable(error)))?;
            let attempt =
                match checkpoint_in(self, &mut session, id, at, funded, Some(authority)).await {
                    Ok(
                        outcome @ (UsageCheckpointOutcome::Unchanged
                        | UsageCheckpointOutcome::Superseded),
                    ) => CheckpointAttempt::ReadOnly(outcome),
                    Ok(outcome @ UsageCheckpointOutcome::Recorded(_)) => {
                        CheckpointAttempt::Recorded(outcome)
                    }
                    Err(UsageRecordError::Conflict(cause)) => CheckpointAttempt::Conflict(cause),
                    Err(UsageRecordError::Transaction(TransactionEventError::Driver(error))) => {
                        if is_transient(&error) {
                            CheckpointAttempt::TransientDriver
                        } else {
                            CheckpointAttempt::Driver(error)
                        }
                    }
                    Err(UsageRecordError::Transaction(TransactionEventError::Domain(error))) => {
                        CheckpointAttempt::Domain(error)
                    }
                };
            let outcome = match checkpoint_attempt_plan(attempt) {
                CheckpointAttemptPlan::Commit(outcome) => outcome,
                CheckpointAttemptPlan::Abort(outcome) => {
                    let _ = session.abort_guarded().await;
                    match outcome {
                        CheckpointAbort::Return(outcome) => return Ok(outcome),
                        CheckpointAbort::Retry => continue,
                        CheckpointAbort::Driver(error) => {
                            return Err(CheckpointFailure::Stop(unavailable(error)))
                        }
                        CheckpointAbort::Domain(error) => {
                            return Err(CheckpointFailure::Stop(error))
                        }
                        CheckpointAbort::Conflict(cause) => {
                            return Err(CheckpointFailure::Conflict(cause))
                        }
                    }
                }
            };
            let commit = match commit_transaction(&mut session).await {
                CommitOutcome::Committed => CheckpointCommit::Committed,
                CommitOutcome::Retry(_) => CheckpointCommit::Retry,
                CommitOutcome::Unknown(error) => CheckpointCommit::Unknown(error),
                CommitOutcome::Failed(error) => CheckpointCommit::Failed(error),
            };
            match checkpoint_commit_plan(commit) {
                CheckpointCommitPlan::Return => return Ok(outcome),
                CheckpointCommitPlan::Retry => continue,
                // Retry on the next sweep with the same source records. A committed
                // interval will already have advanced last_observed_at.
                CheckpointCommitPlan::Stop(error) => {
                    return Err(CheckpointFailure::Stop(unavailable(error)))
                }
            }
        }
        Err(checkpoint_exhausted())
    }
}

pub(in crate::store) async fn checkpoint(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    id: &str,
    at: &str,
    funded: bool,
) -> Result<(), TransactionEventError> {
    match checkpoint_in(store, session, id, at, funded, None).await? {
        UsageCheckpointOutcome::Recorded(_) | UsageCheckpointOutcome::Unchanged => Ok(()),
        UsageCheckpointOutcome::Superseded => {
            Err(TransactionEventError::Domain(SandboxStoreError::Conflict))
        }
    }
}

async fn checkpoint_in(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    id: &str,
    at: &str,
    funded: bool,
    captured: Option<&UsageCheckpointAuthority>,
) -> Result<UsageCheckpointOutcome, UsageRecordError> {
    use TransactionEventError::{Domain, Driver};
    let Some(document) = store
        .sandboxes
        .find_one(doc! { "_id": id })
        .session(&mut *session)
        .await
        .map_err(Driver)?
    else {
        return Ok(if captured.is_some() {
            UsageCheckpointOutcome::Superseded
        } else {
            UsageCheckpointOutcome::Unchanged
        });
    };
    let current = UsageCheckpointAuthority::read(&document).map_err(Domain)?;
    if captured.is_some_and(|captured| captured != &current) {
        tracing::debug!(
            sandbox_id = id,
            "usage checkpoint superseded by runtime authority"
        );
        return Ok(UsageCheckpointOutcome::Superseded);
    }
    let sandbox = crate::store::sandboxes::read_sandbox(&document).map_err(Domain)?;
    // An observation made after retirement can still meter retained home
    // storage. The captured retirement state rejects callbacks from before it.
    if let Some(generation) = current.generation.filter(|_| !current.retired) {
        if !fence_runtime_usage(&store.sandboxes, session, id, generation).await? {
            return Ok(UsageCheckpointOutcome::Superseded);
        }
    }
    let seq = document
        .get_i64("last_seq")
        .map_err(|error| Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let seq = unsigned(seq, "sandbox sequence")
        .map_err(|error| Domain(SandboxStoreError::Corrupt(error)))?;
    let event = record_observation(
        store,
        session,
        &sandbox,
        seq,
        at,
        (seq, sandbox.revision),
        if store.usage_capture.is_some() {
            UsageObservation::CaptureCheckpoint
        } else if funded {
            UsageObservation::FundedCheckpoint
        } else {
            UsageObservation::Checkpoint
        },
        None,
    )
    .await?;
    Ok(event.map_or(UsageCheckpointOutcome::Unchanged, |event| {
        UsageCheckpointOutcome::Recorded(Box::new(event))
    }))
}

pub(in crate::store) async fn fence_runtime_usage(
    collection: &mongodb::Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    generation: u64,
) -> Result<bool, TransactionEventError> {
    use TransactionEventError::{Domain, Driver};
    let outcome = side_write_with_generation(
        collection,
        session,
        id,
        generation,
        doc! {"$inc":{"runtime_usage_write_guard":1_i64}},
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => Driver(error),
        GuardedWriteError::Invalid(error) => Domain(SandboxStoreError::Corrupt(error)),
    })?;
    Ok(outcome == TransitionOutcome::Applied)
}
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
