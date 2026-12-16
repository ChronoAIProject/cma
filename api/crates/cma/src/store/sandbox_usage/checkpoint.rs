//! Bound live billing intervals and initialize pre-metering Sandboxes safely.
use super::checkpoint_lease::CheckpointLease;
use super::*;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, unsigned, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::{GuardedTerminal as _, KillOnDrop};
use cma_am_mongo_primitives::guarded::{
    side_write_with_generation, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, SandboxStatus};
use mongodb::bson::Bson;

mod worker;

const LIVE_STATUSES: &[SandboxStatus] = &[
    SandboxStatus::Provisioning,
    SandboxStatus::Active,
    SandboxStatus::Pausing,
    SandboxStatus::Reviving,
    SandboxStatus::Rotating,
    SandboxStatus::Retiring,
];
const RETAINED_STATUSES: &[SandboxStatus] = &[SandboxStatus::Paused, SandboxStatus::Failed];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UsageCheckpointAuthority {
    pub(super) sandbox_id: String,
    owner: String,
    created_at: String,
    pub(super) status: String,
    pub(super) revision: i64,
    pub(super) source_seq: i64,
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
    pub(super) fn projection() -> Document {
        doc! {
            "_id": 1, "owner": 1, "record.created_at": 1,
            "runtime_generation": 1, "op_lease": 1, "status": 1,
            "revision": 1, "last_seq": 1,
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
            status: row.get_str("status").map_err(invalid)?.into(),
            revision: row.get_i64("revision").map_err(invalid)?,
            source_seq: row.get_i64("last_seq").map_err(invalid)?,
            generation,
            operation,
        })
    }
}

impl MongoSandboxStore {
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
        self.checkpoint_attempt(id, at, funded, authority, None)
            .await
    }

    async fn checkpoint_attempt(
        &self,
        id: &str,
        at: &str,
        funded: bool,
        authority: &UsageCheckpointAuthority,
        lease: Option<(&CheckpointLease, u64)>,
    ) -> Result<UsageCheckpointOutcome, SandboxStoreError> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            let cleanup = KillOnDrop::arm(&session);
            start_transaction(&mut session).await.map_err(unavailable)?;
            let result = async {
                if let Some((lease, _)) = lease {
                    lease.require_current(self, &mut session).await?;
                    #[cfg(test)]
                    tests::races::pause(tests::races::Point::LeaseRead).await;
                }
                let outcome = checkpoint_in(
                    self,
                    &mut session,
                    id,
                    at,
                    funded,
                    Some(authority),
                    lease.is_some(),
                )
                .await?;
                if !matches!(outcome, UsageCheckpointOutcome::Superseded) {
                    if let Some((lease, cadence)) = lease {
                        #[cfg(test)]
                        tests::races::pause(tests::races::Point::EvidenceWritten).await;
                        lease.finish(self, &mut session, cadence).await?;
                    }
                }
                Ok(outcome)
            }
            .await;
            let outcome = match result {
                Ok(outcome)
                    if matches!(outcome, UsageCheckpointOutcome::Superseded)
                        || (lease.is_none()
                            && matches!(outcome, UsageCheckpointOutcome::Unchanged)) =>
                {
                    if session.abort_guarded().await.is_ok() {
                        cleanup.disarm();
                    }
                    return Ok(outcome);
                }
                Ok(outcome) => outcome,
                Err(TransactionEventError::Driver(error)) if is_transient(&error) => {
                    if session.abort_guarded().await.is_ok() {
                        cleanup.disarm();
                    }
                    continue;
                }
                Err(error) => {
                    if session.abort_guarded().await.is_ok() {
                        cleanup.disarm();
                    }
                    return Err(match error {
                        TransactionEventError::Driver(error) => unavailable(error),
                        TransactionEventError::Domain(error) => error,
                    });
                }
            };
            let commit = commit_transaction(&mut session).await;
            cleanup.disarm();
            match commit {
                CommitOutcome::Committed => return Ok(outcome),
                CommitOutcome::Retry(_) => continue,
                // Retry on the next sweep with the same source records. A committed
                // interval will already have advanced last_observed_at.
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    return Err(unavailable(error))
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}

pub(in crate::store) async fn checkpoint(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    id: &str,
    at: &str,
    funded: bool,
) -> Result<(), TransactionEventError> {
    match checkpoint_in(store, session, id, at, funded, None, false).await? {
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
    leased_recovery: bool,
) -> Result<UsageCheckpointOutcome, TransactionEventError> {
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
    // Erasure owns the parent once its durable claim is present. The
    // subsequent parent write also conflicts with a concurrent claim.
    if leased_recovery
        && document.contains_key(crate::store::account_erasure::sandbox_claims::FIELD)
    {
        return Ok(UsageCheckpointOutcome::Superseded);
    }
    let current = UsageCheckpointAuthority::read(&document).map_err(Domain)?;
    if captured.is_some_and(|captured| captured != &current) {
        tracing::debug!(
            sandbox_id = id,
            "usage checkpoint superseded by runtime authority"
        );
        return Ok(UsageCheckpointOutcome::Superseded);
    }
    let sandbox = if leased_recovery && current.status == SandboxStatus::Retired.as_str() {
        let (sandbox, legacy) =
            super::checkpoint_finalization::read_terminal(&document).map_err(Domain)?;
        super::checkpoint_finalization::retain_unresolved(store, session, &current, legacy).await?;
        sandbox
    } else {
        crate::store::sandboxes::read_sandbox(&document).map_err(Domain)?
    };
    // An observation made after retirement can still meter retained home
    // storage. The captured retirement state rejects callbacks from before it.
    if let Some(generation) = current
        .generation
        .filter(|_| current.status != SandboxStatus::Retired.as_str())
    {
        if !fence_runtime_usage(&store.sandboxes, session, id, generation).await? {
            return Ok(UsageCheckpointOutcome::Superseded);
        }
    } else if leased_recovery {
        // With no active generation, the exact parent revision still needs
        // a write fence against a concurrent release or lifecycle commit.
        let updated = store
            .sandboxes
            .update_one(
                doc! {"_id":id,"owner":&current.owner,"revision":current.revision,
                "last_seq":current.source_seq,"status":&current.status},
                doc! {"$inc":{"runtime_usage_write_guard":1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if updated.matched_count != 1 {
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

#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
fn meter_lanes_cover_all_nonretired_states_once() {
    use SandboxStatus::*;
    for status in [
        Provisioning,
        Active,
        Pausing,
        Paused,
        Reviving,
        Rotating,
        Retiring,
        Failed,
        Retired,
    ] {
        let count = LIVE_STATUSES
            .iter()
            .chain(RETAINED_STATUSES)
            .filter(|entry| **entry == status)
            .count();
        assert_eq!(count, usize::from(status != Retired));
    }
    assert_eq!(RETAINED_STATUSES, &[Paused, Failed]);
}
