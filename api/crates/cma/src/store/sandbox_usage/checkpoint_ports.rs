//! Connect Usage checkpointing to the canonical Sandbox and guarded MongoDB session.

use super::*;
use crate::store::sandbox_mongo::{
    commit_transaction, start_transaction, unsigned, CommitOutcome, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    side_write_with_generation, GuardedWriteError, TransitionOutcome,
};
use cma_usage::{
    checkpoint_authority_rules::UsageCheckpointAuthority,
    checkpoint_sweep::{checkpoint_observed_result, checkpoint_public_error, CheckpointConflicts},
    sandbox_usage_checkpoint::{self, CheckpointError, CheckpointPort, CheckpointTransactionError},
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, SandboxStatus};
use mongodb::{bson::Bson, error::Error, Client, Collection};
use sandbox_usage_checkpoint::{authority_projection, CheckpointTime};
use std::sync::Arc;

#[path = "checkpoint/paced.rs"]
mod paced;
pub(crate) use paced::{
    LowCheckpointOwner, LowCheckpointOwners, LowCheckpointPage, LowCheckpointSchedule,
};

pub(in crate::store) use cma_usage::sandbox_usage_checkpoint::UsageCheckpointOutcome;

// formal: blocked — Decode MongoDB authority fields and the canonical ActiveOpLease before Usage applies checkpoint_authority. | sandbox_usage_checkpoint_sweep_continues_after_persistent_identity_conflict
pub(in crate::store) fn read_checkpoint_authority(
    row: &Document,
) -> Result<UsageCheckpointAuthority, SandboxStoreError> {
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
    Ok(UsageCheckpointAuthority {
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

#[async_trait::async_trait]
impl CheckpointPort for MongoSandboxStore {
    type Sandbox = Sandbox;
    type DomainError = SandboxStoreError;
    const ATTEMPTS: usize = TRANSACTION_ATTEMPTS;

    // formal: no decision — Borrow the existing MongoDB client for checkpoint sessions.
    fn client(&self) -> &Client {
        &self.client
    }

    // formal: no decision — Borrow the original Sandbox collection.
    fn sandboxes(&self) -> &Collection<Document> {
        &self.sandboxes
    }

    // formal: blocked — Supply the original MongoDB collections to the proved usage_source_dispatch metering path. | sandbox_usage_checkpoint_sweep_continues_after_persistent_identity_conflict
    fn usage(&self) -> UsagePersistence<'_> {
        usage_persistence(self)
    }

    // formal: blocked — The MongoDB and canonical ActiveOpLease decoders supply the exact record used by checkpoint_authority. | sandbox_usage_checkpoint_sweep_continues_after_persistent_identity_conflict
    fn decode_authority(
        &self,
        document: &Document,
    ) -> Result<UsageCheckpointAuthority, SandboxStoreError> {
        read_checkpoint_authority(document)
    }

    // formal: blocked — Decode the canonical Sandbox after Usage applies checkpoint_authority. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
    fn decode_sandbox(&self, document: &Document) -> Result<Sandbox, SandboxStoreError> {
        crate::store::sandboxes::read_sandbox(document)
    }

    // formal: blocked — Supply the canonical Sandbox observation to the proved Usage source dispatch. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
    fn observation<'a>(&self, sandbox: &'a Sandbox) -> Observation<'a> {
        Observation::from(sandbox)
    }

    // formal: no decision — Project presence of the exact capture port used by usage_checkpoint_mode.
    fn capture_enabled(&self) -> bool {
        self.usage_capture.is_some()
    }

    // formal: no decision — Retain the error from the original BSON or Usage record decoder.
    fn corrupt(&self, error: String) -> SandboxStoreError {
        SandboxStoreError::Corrupt(error)
    }

    // formal: blocked — Start the original guarded MongoDB session before the proved checkpoint_attempt_plan. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
    async fn start(&self, session: &mut ClientSession) -> Result<(), Error> {
        start_transaction(session).await
    }

    // formal: blocked — Abort the MongoDB transaction when required by checkpoint_attempt_plan. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
    async fn abort(&self, session: &mut ClientSession) {
        let _ = session.abort_guarded().await;
    }

    // formal: blocked — Preserve the guarded MongoDB commit outcome consumed by checkpoint_commit_plan. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
    async fn commit(&self, session: &mut ClientSession) -> CommitOutcome {
        commit_transaction(session).await
    }

    // formal: blocked — Execute the original MongoDB write for the generation carried by checkpoint_authority. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
    async fn fence_runtime(
        &self,
        session: &mut ClientSession,
        id: &str,
        generation: u64,
    ) -> Result<bool, CheckpointTransactionError<SandboxStoreError>> {
        fence_runtime_usage(&self.sandboxes, session, id, generation)
            .await
            .map_err(checkpoint_transaction_error)
    }

    // formal: blocked — Run the existing application capture on the same MongoDB session and Usage record. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
    async fn capture(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        recorded: Option<(SandboxUsage, UsageEvent)>,
    ) -> Result<Option<UsageEvent>, CheckpointTransactionError<SandboxStoreError>> {
        capture_observation(self, session, sandbox, recorded)
            .await
            .map_err(checkpoint_transaction_error)
    }
}

impl MongoSandboxStore {
    // formal: blocked — Route the application clock and Tokio stop signal to checkpoint_step's MongoDB worker. | sandbox_usage_checkpoint_sweep_continues_after_persistent_identity_conflict
    pub(crate) fn spawn_usage_meter(
        self: Arc<Self>,
        stop: tokio::sync::watch::Receiver<bool>,
        schedule: tokio::sync::watch::Receiver<LowCheckpointSchedule>,
    ) -> tokio::task::JoinHandle<()> {
        sandbox_usage_checkpoint::spawn_usage_meter(
            self,
            stop,
            layer2_core::now_rfc3339,
            move |owner| schedule.borrow().owner_expiry(owner),
            unavailable,
        )
    }

    #[cfg(test)]
    pub(in crate::store) async fn checkpoint_usage(
        &self,
        schedule: &tokio::sync::watch::Receiver<LowCheckpointSchedule>,
        observation_time: impl FnMut() -> String,
        conflicts: &mut CheckpointConflicts,
    ) -> Result<(), SandboxStoreError> {
        sandbox_usage_checkpoint::checkpoint_usage(
            self,
            observation_time,
            |owner| schedule.borrow().owner_expiry(owner),
            conflicts,
        )
        .await
        .map_err(unavailable)
    }

    // formal: blocked — Apply the proved minute rule and guarded checkpoint on the original MongoDB session. | sandbox_usage_checkpoint_sweep_continues_after_persistent_identity_conflict
    pub(in crate::store) async fn checkpoint_usage_minute(
        &self,
        id: &str,
        cutoff: u64,
        authority: &UsageCheckpointAuthority,
    ) -> Result<UsageCheckpointOutcome, SandboxStoreError> {
        sandbox_usage_checkpoint::checkpoint_usage_at(
            self,
            id,
            CheckpointTime::Minute(cutoff),
            false,
            authority,
        )
        .await
        .map_err(checkpoint_error)
        .map_err(unavailable)
    }

    #[cfg(test)]
    pub(crate) async fn checkpoint_usage_one(
        &self,
        id: &str,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        self.checkpoint_usage_observed(id, at, false).await
    }

    // formal: blocked — Await the guarded MongoDB checkpoint and apply checkpoint_observed_result to its actual outcome. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
    pub(crate) async fn checkpoint_usage_observed(
        &self,
        id: &str,
        at: &str,
        funded: bool,
    ) -> Result<(), SandboxStoreError> {
        let outcome = sandbox_usage_checkpoint::checkpoint_usage_observed(self, id, at, funded)
            .await
            .map_err(checkpoint_error)
            .map_err(unavailable)?;
        checkpoint_observed_result(
            &outcome,
            CheckpointTransactionError::Domain(SandboxStoreError::Conflict),
        )
        .map_err(unavailable)
    }

    #[cfg(test)]
    // formal: blocked — Publish only the committed outcome from checkpoint_attempt_plan on the original MongoDB session. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
    pub(crate) async fn checkpoint_usage_at(
        &self,
        id: &str,
        at: &str,
        funded: bool,
        authority: &UsageCheckpointAuthority,
    ) -> Result<UsageCheckpointOutcome, SandboxStoreError> {
        sandbox_usage_checkpoint::checkpoint_usage_at(
            self,
            id,
            CheckpointTime::Observed(at),
            funded,
            authority,
        )
        .await
        .map_err(checkpoint_error)
        .map_err(unavailable)
    }
}

// formal: blocked — Meter on the caller's MongoDB session without starting or committing a second transaction. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
pub(in crate::store) async fn checkpoint(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    id: &str,
    at: &str,
    funded: bool,
) -> Result<(), TransactionEventError> {
    let outcome = sandbox_usage_checkpoint::checkpoint_in(
        store,
        session,
        id,
        CheckpointTime::Observed(at),
        funded,
        None,
    )
    .await
    .map_err(checkpoint_error)
    .map_err(transaction_event_error)?;
    checkpoint_observed_result(
        &outcome,
        CheckpointTransactionError::Domain(SandboxStoreError::Conflict),
    )
    .map_err(transaction_event_error)
}

// formal: blocked — Interpret the MongoDB guarded side-write result feeding the generation fence selected by checkpoint_authority. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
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

// formal: blocked — Retain driver and domain failure tags at the MongoDB capture and fence boundary. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
fn checkpoint_transaction_error(
    error: TransactionEventError,
) -> CheckpointTransactionError<SandboxStoreError> {
    match error {
        TransactionEventError::Driver(error) => CheckpointTransactionError::Driver(error),
        TransactionEventError::Domain(error) => CheckpointTransactionError::Domain(error),
    }
}

// formal: blocked — Preserve both original MongoDB transaction failure carriers. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
fn transaction_event_error(
    error: CheckpointTransactionError<SandboxStoreError>,
) -> TransactionEventError {
    match error {
        CheckpointTransactionError::Driver(error) => TransactionEventError::Driver(error),
        CheckpointTransactionError::Domain(error) => TransactionEventError::Domain(error),
    }
}

// formal: blocked — Translate the counted MongoDB checkpoint failure with checkpoint_public_error. | sandbox_usage_checkpoint_sweep_continues_after_persistent_identity_conflict
fn checkpoint_error(
    error: CheckpointError<SandboxStoreError>,
) -> CheckpointTransactionError<SandboxStoreError> {
    checkpoint_public_error(
        error,
        CheckpointTransactionError::Domain(SandboxStoreError::Conflict),
    )
}

// formal: blocked — Serialize the MongoDB driver error with the existing Sandbox availability diagnostic. | sandbox_usage_checkpoint_concurrency_restart_and_summary_are_exact
fn unavailable(error: CheckpointTransactionError<SandboxStoreError>) -> SandboxStoreError {
    match error {
        CheckpointTransactionError::Driver(error) => {
            SandboxStoreError::Unavailable(error.to_string())
        }
        CheckpointTransactionError::Domain(error) => error,
    }
}
