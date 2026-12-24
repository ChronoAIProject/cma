//! Admit startup writers before MongoDB opens their transaction snapshot.

use super::{MongoSandboxStore, SandboxStoreError, TransactionScope};
use crate::store::{
    agent_ownership::MongoAgentOwnership,
    contention::backoff,
    member_write_diagnostics::driver_code,
    sandbox_mongo::{
        abort_with_acknowledgment, commit_transaction, confirm_precommit_abort, is_transient,
        CommitOutcome,
    },
    transaction_terminal::{run_admitted_until_settled, AdmittedTransaction},
};
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{execution_authority, STORE_DEADLINE_MS};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

mod to_cma_core_store;
pub(in crate::store) use to_cma_core_store::run;
pub(crate) use to_cma_core_store::run_boxed;

pub(crate) enum Outcome<T> {
    Settled(T),
    Unknown(T, mongodb::error::Error),
    Exhausted(mongodb::error::Error),
    Deadline,
}

enum Attempt<T> {
    Settled(T),
    Commit(T, CommitOutcome),
    Aborted(mongodb::error::Error),
    Deadline,
}

pub(crate) fn cutoff(operation_deadline_ms: Option<i64>) -> Instant {
    let now = Instant::now();
    let budget = Duration::from_millis(STORE_DEADLINE_MS);
    let remaining = operation_deadline_ms.map_or(budget, |deadline| {
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        Duration::from_millis(deadline.saturating_sub(now_ms).max(0) as u64).min(budget)
    });
    let local = now + remaining;
    execution_authority()
        .and_then(|authority| authority.established_deadline())
        .map_or(local, |authority| local.min(authority))
}

pub(crate) enum WriteError {
    Driver(mongodb::error::Error),
    Store(SandboxStoreError),
}

impl From<mongodb::error::Error> for WriteError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl From<SandboxStoreError> for WriteError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Store(error)
    }
}

impl From<GuardedWriteError> for WriteError {
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(error) => Self::Store(SandboxStoreError::Corrupt(error)),
        }
    }
}

fn deadline_outcome<T>(last_abort: Option<mongodb::error::Error>) -> Outcome<T> {
    last_abort.map_or(Outcome::Deadline, Outcome::Exhausted)
}

pub(crate) const WRITE_CONFLICT: &str = "Agent startup MongoDB WriteConflict (112)";
pub(crate) const TRANSIENT_ABORT: &str = "Agent startup MongoDB TransientTransactionError";
pub(crate) const UNKNOWN_COMMIT: &str = "Agent startup MongoDB commit outcome unknown";
pub(crate) const DEADLINE: &str = "Agent startup transaction timed out";

pub(crate) fn driver_error(error: mongodb::error::Error) -> SandboxStoreError {
    use mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT;
    let code = driver_code(&error);
    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) {
        return unavailable(UNKNOWN_COMMIT);
    }
    if code == Some(112) {
        return unavailable(WRITE_CONFLICT);
    }
    if is_transient(&error) {
        return unavailable(TRANSIENT_ABORT);
    }
    unavailable(error)
}

pub(in crate::store) fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

pub(crate) fn deadline_error() -> SandboxStoreError {
    unavailable(DEADLINE)
}

pub(in crate::store) async fn confirm_starting_postimage(
    store: &MongoSandboxStore,
    filter: mongodb::bson::Document,
) -> Result<bool, SandboxStoreError> {
    use mongodb::options::{ReadConcern, ReadPreference};
    store
        .agents
        .find_one(filter)
        .read_concern(ReadConcern::majority())
        .selection_criteria(ReadPreference::Primary.into())
        .await
        .map(|row| row.is_some())
        .map_err(unavailable)
}
