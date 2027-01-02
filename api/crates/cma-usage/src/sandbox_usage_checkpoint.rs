//! Meter Sandbox usage on the application's existing guarded MongoDB session.

use crate::checkpoint_authority_rules::{
    checkpoint_authority, CheckpointAuthorityPlan, UsageCheckpointAuthority,
};
use crate::checkpoint_sweep::{
    checkpoint_attempt_plan, checkpoint_commit_plan, checkpoint_exhausted, checkpoint_report,
    checkpoint_step, checkpoint_success, skip_periodic_checkpoint, CheckpointAbort,
    CheckpointAttempt, CheckpointAttemptPlan, CheckpointCommit, CheckpointCommitPlan,
    CheckpointConflict, CheckpointConflicts, CheckpointFailure, CheckpointOutcome,
};
use crate::sandbox_usage::{
    minute_checkpoint::{minute_record_at, CheckpointWatermark},
    Observation, SandboxUsage, UsageEvent,
};
use crate::usage_persistence::{UsagePersistence, UsageWriteError};
use crate::usage_record_codec::read_state;
use crate::usage_store_rules::usage_checkpoint_mode;
use cma_kit_mongo::{
    transactions::{is_transient, CommitResolution},
    unsigned,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    Client, ClientSession, Collection,
};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

const SWEEP_PAGE_SIZE: i64 = 100;

pub type UsageCheckpointOutcome = CheckpointOutcome<Box<UsageEvent>>;

#[derive(Clone, Copy)]
pub enum CheckpointTime<'a> {
    Observed(&'a str),
    Minute(u64),
}

pub enum CheckpointTransactionError<E> {
    Driver(Error),
    Domain(E),
}

pub type CheckpointError<E> = CheckpointFailure<CheckpointTransactionError<E>>;

/// Keep the canonical Sandbox decoder and the application transaction fences on the caller side.
#[async_trait::async_trait]
pub trait CheckpointPort: Send + Sync {
    type Sandbox: Send + Sync;
    type DomainError: Send;

    const ATTEMPTS: usize;

    fn client(&self) -> &Client;
    fn sandboxes(&self) -> &Collection<Document>;
    fn usage(&self) -> UsagePersistence<'_>;
    fn decode_authority(
        &self,
        document: &Document,
    ) -> Result<UsageCheckpointAuthority, Self::DomainError>;
    fn decode_sandbox(&self, document: &Document) -> Result<Self::Sandbox, Self::DomainError>;
    fn observation<'a>(&self, sandbox: &'a Self::Sandbox) -> Observation<'a>;
    fn capture_enabled(&self) -> bool;
    fn corrupt(&self, error: String) -> Self::DomainError;

    async fn start(&self, session: &mut ClientSession) -> Result<(), Error>;
    async fn abort(&self, session: &mut ClientSession);
    async fn commit(&self, session: &mut ClientSession) -> CommitResolution<Error>;

    async fn fence_runtime(
        &self,
        session: &mut ClientSession,
        id: &str,
        generation: u64,
    ) -> Result<bool, CheckpointTransactionError<Self::DomainError>>;

    async fn capture(
        &self,
        session: &mut ClientSession,
        sandbox: &Self::Sandbox,
        recorded: Option<(SandboxUsage, UsageEvent)>,
    ) -> Result<Option<UsageEvent>, CheckpointTransactionError<Self::DomainError>>;
}

// formal: no decision — Name the retained MongoDB authority projection.
pub fn authority_projection() -> Document {
    doc! {
        "_id": 1, "owner": 1, "record.created_at": 1,
        "runtime_generation": 1, "op_lease": 1, "status": 1,
    }
}

// formal: core — Tokio watch and interval drive MongoDB sweeps that apply the proved checkpoint_step. | checkpoint_sweep::checkpoint_step
pub fn spawn_usage_meter<P: CheckpointPort + 'static, S>(
    port: Arc<P>,
    mut stop: tokio::sync::watch::Receiver<bool>,
    observation_time: fn() -> String,
    scheduled_owner_expiry: S,
    display_error: fn(CheckpointTransactionError<P::DomainError>) -> P::DomainError,
) -> tokio::task::JoinHandle<()>
where
    P::DomainError: std::fmt::Display,
    S: Fn(&str) -> Option<u64> + Send + Sync + 'static,
{
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(300));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                _ = interval.tick() => {
                    // Cancellation drops the same in-flight session as the original sweep.
                    tokio::select! {
                        _ = stop.changed() => break,
                        _ = checkpoint_and_report(port.as_ref(), observation_time, &scheduled_owner_expiry, display_error) => {}
                    }
                }
            }
        }
    })
}

// formal: core — tracing reports the MongoDB outcome and the counts when checkpoint_report requires it. | checkpoint_sweep::checkpoint_report
async fn checkpoint_and_report<P: CheckpointPort>(
    port: &P,
    observation_time: fn() -> String,
    scheduled_owner_expiry: &(impl Fn(&str) -> Option<u64> + Sync),
    display_error: fn(CheckpointTransactionError<P::DomainError>) -> P::DomainError,
) where
    P::DomainError: std::fmt::Display,
{
    let mut conflicts = CheckpointConflicts::default();
    let result = checkpoint_usage(
        port,
        observation_time,
        scheduled_owner_expiry,
        &mut conflicts,
    )
    .await;
    if checkpoint_report(&conflicts) {
        tracing::error!(
            attempts_exhausted = conflicts.attempts_exhausted,
            identity_mismatch = conflicts.identity_mismatch,
            state_write_miss = conflicts.state_write_miss,
            "sandbox usage checkpoint conflicts"
        );
    }
    if let Err(error) = result {
        tracing::error!(error = %display_error(error), "sandbox usage checkpoint failed");
    }
}

// formal: core — Advance the MongoDB cursor after the proved result classification permits it. | checkpoint_sweep::checkpoint_step
pub async fn checkpoint_usage<P: CheckpointPort>(
    port: &P,
    mut observation_time: impl FnMut() -> String,
    scheduled_owner_expiry: impl Fn(&str) -> Option<u64>,
    conflicts: &mut CheckpointConflicts,
) -> Result<(), CheckpointTransactionError<P::DomainError>> {
    let mut after = String::new();
    loop {
        let mut cursor = port
            .sandboxes()
            .find(doc! { "_id": { "$gt": &after } })
            .projection(authority_projection())
            .sort(doc! { "_id": 1 })
            .limit(SWEEP_PAGE_SIZE)
            .await
            .map_err(CheckpointTransactionError::Driver)?;
        let mut count = 0;
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(CheckpointTransactionError::Driver)?
        {
            let at = observation_time();
            let authority = port
                .decode_authority(&document)
                .map_err(CheckpointTransactionError::Domain)?;
            let expiry = scheduled_owner_expiry(&authority.owner);
            let wall_ms = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX);
            if !skip_periodic_checkpoint(document.get_str("status").ok(), expiry, wall_ms) {
                let result = checkpoint_usage_at(
                    port,
                    &authority.sandbox_id,
                    CheckpointTime::Observed(&at),
                    false,
                    &authority,
                )
                .await;
                checkpoint_step(conflicts, result.map(|_| ()))?;
            }
            after = authority.sandbox_id;
            count += 1;
        }
        if count < SWEEP_PAGE_SIZE {
            return Ok(());
        }
        tokio::task::yield_now().await;
    }
}

// formal: core — MongoDB supplies the captured document and the async attempt consumes checkpoint_attempt_plan. | checkpoint_sweep::checkpoint_attempt_plan
pub async fn checkpoint_usage_observed<P: CheckpointPort>(
    port: &P,
    id: &str,
    at: &str,
    funded: bool,
) -> Result<UsageCheckpointOutcome, CheckpointError<P::DomainError>> {
    let Some(row) = port
        .sandboxes()
        .find_one(doc! {"_id": id})
        .projection(authority_projection())
        .await
        .map_err(|error| CheckpointFailure::Stop(CheckpointTransactionError::Driver(error)))?
    else {
        return Ok(UsageCheckpointOutcome::Unchanged);
    };
    let authority = port
        .decode_authority(&row)
        .map_err(|error| CheckpointFailure::Stop(CheckpointTransactionError::Domain(error)))?;
    checkpoint_usage_at(port, id, CheckpointTime::Observed(at), funded, &authority).await
}

/// Publish usage under a captured source and return only committed accounting.
// formal: core — Interpret the actual MongoDB attempt with the proved abort and commit plan. | checkpoint_sweep::checkpoint_attempt_plan
pub async fn checkpoint_usage_at<P: CheckpointPort>(
    port: &P,
    id: &str,
    at: CheckpointTime<'_>,
    funded: bool,
    authority: &UsageCheckpointAuthority,
) -> Result<UsageCheckpointOutcome, CheckpointError<P::DomainError>> {
    use CheckpointTransactionError::{Domain, Driver};

    for _ in 0..P::ATTEMPTS {
        let mut session = port
            .client()
            .start_session()
            .await
            .map_err(|error| CheckpointFailure::Stop(Driver(error)))?;
        port.start(&mut session)
            .await
            .map_err(|error| CheckpointFailure::Stop(Driver(error)))?;
        let attempt = match checkpoint_in(port, &mut session, id, at, funded, Some(authority)).await
        {
            Ok(outcome) => checkpoint_success(outcome),
            Err(CheckpointFailure::Conflict(cause)) => CheckpointAttempt::Conflict(cause),
            Err(CheckpointFailure::Stop(Driver(error))) if is_transient(&error) => {
                CheckpointAttempt::TransientDriver
            }
            Err(CheckpointFailure::Stop(Driver(error))) => CheckpointAttempt::Driver(error),
            Err(CheckpointFailure::Stop(Domain(error))) => CheckpointAttempt::Domain(error),
        };
        let outcome = match checkpoint_attempt_plan(attempt) {
            CheckpointAttemptPlan::Commit(outcome) => outcome,
            CheckpointAttemptPlan::Abort(outcome) => {
                port.abort(&mut session).await;
                match outcome {
                    CheckpointAbort::Return(outcome) => return Ok(outcome),
                    CheckpointAbort::Retry => continue,
                    CheckpointAbort::Driver(error) => {
                        return Err(CheckpointFailure::Stop(Driver(error)))
                    }
                    CheckpointAbort::Domain(error) => {
                        return Err(CheckpointFailure::Stop(Domain(error)))
                    }
                    CheckpointAbort::Conflict(cause) => {
                        return Err(CheckpointFailure::Conflict(cause))
                    }
                }
            }
        };
        let commit = checkpoint_commit_observation(port.commit(&mut session).await);
        match checkpoint_commit_plan(commit) {
            CheckpointCommitPlan::Return => return Ok(outcome),
            CheckpointCommitPlan::Retry => continue,
            // A committed interval already advanced last_observed_at before the next sweep.
            CheckpointCommitPlan::Stop(error) => {
                return Err(CheckpointFailure::Stop(Driver(error)))
            }
        }
    }
    Err(checkpoint_exhausted())
}

// formal: core — Apply the proved checkpoint_authority rule before decoding the canonical Sandbox or recording Usage. | checkpoint_authority_rules::checkpoint_authority
pub async fn checkpoint_in<P: CheckpointPort>(
    port: &P,
    session: &mut ClientSession,
    id: &str,
    at: CheckpointTime<'_>,
    funded: bool,
    captured: Option<&UsageCheckpointAuthority>,
) -> Result<UsageCheckpointOutcome, CheckpointError<P::DomainError>> {
    use CheckpointTransactionError::{Domain, Driver};

    let document = port
        .sandboxes()
        .find_one(doc! { "_id": id })
        .session(&mut *session)
        .await
        .map_err(|error| CheckpointFailure::Stop(Driver(error)))?;
    let current = document
        .as_ref()
        .map(|document| port.decode_authority(document))
        .transpose()
        .map_err(|error| CheckpointFailure::Stop(Domain(error)))?;
    let fence = match checkpoint_authority(captured, current.as_ref()) {
        CheckpointAuthorityPlan::Unchanged => return Ok(UsageCheckpointOutcome::Unchanged),
        CheckpointAuthorityPlan::Superseded => {
            if document.is_some() {
                tracing::debug!(
                    sandbox_id = id,
                    "usage checkpoint superseded by runtime authority"
                );
            }
            return Ok(UsageCheckpointOutcome::Superseded);
        }
        CheckpointAuthorityPlan::ObserveUnfenced => None,
        CheckpointAuthorityPlan::FenceGeneration(generation) => Some(generation),
    };
    let Some(document) = document else {
        return Ok(UsageCheckpointOutcome::Unchanged);
    };
    let sandbox = port
        .decode_sandbox(&document)
        .map_err(|error| CheckpointFailure::Stop(Domain(error)))?;
    let seq = document
        .get_i64("last_seq")
        .map_err(|error| CheckpointFailure::Stop(Domain(port.corrupt(error.to_string()))))?;
    let seq = unsigned(seq, "sandbox sequence")
        .map_err(|error| CheckpointFailure::Stop(Domain(port.corrupt(error))))?;
    let observation = port.observation(&sandbox);
    let usage = port.usage();
    let scheduled;
    let (at, prior) = match at {
        CheckpointTime::Observed(at) => (at, None),
        CheckpointTime::Minute(cutoff) => {
            if observation.status != cma_sandbox_domain::status::SandboxStatus::Active {
                return Ok(UsageCheckpointOutcome::Superseded);
            }
            let previous = usage
                .states
                .find_one(doc! {"_id": id})
                .session(&mut *session)
                .await
                .map_err(|error| CheckpointFailure::Stop(Driver(error)))?;
            let state = previous
                .as_ref()
                .map(|row| read_state(row, usage.version))
                .transpose()
                .map_err(|error| CheckpointFailure::Stop(Domain(port.corrupt(error))))?;
            let created =
                cma_types::seconds_from_rfc3339(observation.created_at).ok_or_else(|| {
                    CheckpointFailure::Stop(Domain(
                        port.corrupt("invalid usage creation time".into()),
                    ))
                })?;
            let watermark = state.map(|state| CheckpointWatermark {
                at: state.last_observed_at,
                source_sequence: state.source_seq,
                source_revision: state.source_revision,
            });
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let Some(second) =
                minute_record_at(now, cutoff, created, watermark, (seq, observation.revision))
            else {
                return Ok(UsageCheckpointOutcome::Unchanged);
            };
            let clock = SystemTime::UNIX_EPOCH
                .checked_add(Duration::from_secs(second))
                .ok_or_else(|| {
                    CheckpointFailure::Stop(Domain(
                        port.corrupt("invalid usage checkpoint time".into()),
                    ))
                })?;
            scheduled = cma_types::rfc3339_at(clock);
            (scheduled.as_str(), Some(previous))
        }
    };
    // After retirement a checkpoint can still meter retained home storage.
    if let Some(generation) = fence {
        if !port
            .fence_runtime(session, id, generation)
            .await
            .map_err(CheckpointFailure::Stop)?
        {
            return Ok(UsageCheckpointOutcome::Superseded);
        }
    }
    let mode = usage_checkpoint_mode(port.capture_enabled(), funded);
    let recorded = usage
        .record(
            session,
            &observation,
            seq,
            at,
            (seq, observation.revision),
            || mode,
            prior,
        )
        .await
        .map_err(|error| match error {
            UsageWriteError::Driver(error) => CheckpointFailure::Stop(Driver(error)),
            UsageWriteError::Corrupt(error) => CheckpointFailure::Stop(Domain(port.corrupt(error))),
            UsageWriteError::IdentityMismatch => {
                CheckpointFailure::Conflict(CheckpointConflict::IdentityMismatch)
            }
            UsageWriteError::StateWriteMiss => {
                CheckpointFailure::Conflict(CheckpointConflict::StateWriteMiss)
            }
        })?;
    let event = port
        .capture(session, &sandbox, recorded)
        .await
        .map_err(CheckpointFailure::Stop)?;
    Ok(event.map_or(UsageCheckpointOutcome::Unchanged, |event| {
        UsageCheckpointOutcome::Recorded(Box::new(event))
    }))
}

// formal: blocked — Preserve every disposition of the actual MongoDB CommitResolution for checkpoint_commit_plan. | checkpoint_sweep::checkpoint_commit_observation_preserves_mongodb_result
pub fn checkpoint_commit_observation(outcome: CommitResolution<Error>) -> CheckpointCommit<Error> {
    match outcome {
        CommitResolution::Committed => CheckpointCommit::Committed,
        CommitResolution::Retry(_) => CheckpointCommit::Retry,
        CommitResolution::Unknown(error) => CheckpointCommit::Unknown(error),
        CommitResolution::Failed(error) => CheckpointCommit::Failed(error),
    }
}
