//! Read-only admission history and its guarded MongoDB transaction.

use crate::{
    admission_capacity_counts::CountReadError,
    admission_counts::{AdmissionCapacityCounts, PendingHomesObservation},
    admission_history_rules::{
        admission_history_census, admission_history_read, admission_history_start, HistoryReadPlan,
        HistoryReadResult, HistoryStartPlan, HistoryStartResult,
    },
};
use cma_kit_mongo::{
    retry::contention_backoff,
    transactions::{is_transient, CommitResolution},
};
use cma_types::StoreError;
use futures_util::future::BoxFuture;
use mongodb::{error::Error, Client, ClientSession};

mod history_codec;
mod query;
mod terminal;

pub use history_codec::{change_document, change_key, ChangeCodec};
pub use query::{read_history_in, HistoryCounts, HistoryRecords};
pub use terminal::VerifiedDrift;

type Readiness = Result<(), PendingHomesObservation>;
type SessionOperation =
    for<'a> fn(&'a mut ClientSession) -> BoxFuture<'a, mongodb::error::Result<()>>;

pub struct HistoryTransactions {
    pub attempts: usize,
    pub start: SessionOperation,
    pub abort: SessionOperation,
    pub commit: for<'a> fn(&'a mut ClientSession) -> BoxFuture<'a, CommitResolution<Error>>,
}

#[async_trait::async_trait]
pub trait HistorySnapshot: HistoryCounts {
    type Read: Send;

    async fn readiness(&self) -> Readiness;
    async fn read_in(
        &self,
        session: &mut ClientSession,
        readiness: &Readiness,
    ) -> Result<Self::Read, CountReadError<StoreError, Self::CensusError>>;
    fn counts(read: &Self::Read) -> &AdmissionCapacityCounts;
    fn warn_census_error(error: &Self::CensusError);
    fn report_drift(drift: VerifiedDrift);
}

// formal: core — Preserve the actual MongoDB start, abort, retry and census-refresh phases around the proved snapshot decisions. | admission_history_rules::admission_history_read
pub async fn read_history_snapshot<Snapshot: HistorySnapshot>(
    client: &Client,
    snapshot: &Snapshot,
    transactions: HistoryTransactions,
) -> Result<Snapshot::Read, StoreError> {
    let mut readiness = snapshot.readiness().await;
    for attempt in 0..transactions.attempts {
        contention_backoff(attempt).await;
        let mut session = client
            .start_session()
            .await
            .map_err(|error| unavailable(format!("start admission history session: {error}")))?;
        let start = match (transactions.start)(&mut session).await {
            Ok(()) => HistoryStartResult::Started,
            Err(error) if is_transient(&error) => HistoryStartResult::Transient,
            Err(error) => HistoryStartResult::Failed(error),
        };
        match admission_history_start(start) {
            HistoryStartPlan::Read => {}
            HistoryStartPlan::Retry => continue,
            HistoryStartPlan::Refuse(error) => {
                return Err(unavailable(format!(
                    "start admission history snapshot: {error}"
                )));
            }
        }
        let result = match snapshot.read_in(&mut session, &readiness).await {
            Ok(read) => HistoryReadResult::Complete(read),
            Err(CountReadError::Census(error)) => HistoryReadResult::CensusFailed(error),
            Err(CountReadError::Driver(error)) if is_transient(&error) => {
                HistoryReadResult::TransientDriver
            }
            Err(CountReadError::Driver(error)) => HistoryReadResult::DriverFailed(error),
            Err(CountReadError::Domain(error)) => HistoryReadResult::InvalidRecord(error),
        };
        match admission_history_read(result) {
            HistoryReadPlan::Commit(read) => {
                let outcome = (transactions.commit)(&mut session).await;
                match terminal::finish_history_commit(
                    outcome,
                    Snapshot::counts(&read),
                    Snapshot::report_drift,
                ) {
                    terminal::HistoryFinished::Return => return Ok(read),
                    terminal::HistoryFinished::Retry => continue,
                    terminal::HistoryFinished::Refuse(error) => {
                        return Err(unavailable(format!(
                            "finish admission history snapshot: {error}"
                        )));
                    }
                }
            }
            HistoryReadPlan::AbortAndRefresh(error) => {
                let _ = (transactions.abort)(&mut session).await;
                Snapshot::warn_census_error(&error);
                readiness = Err(admission_history_census(
                    snapshot.readiness().await,
                    PendingHomesObservation::Unavailable,
                ));
            }
            HistoryReadPlan::AbortAndRetry => {
                let _ = (transactions.abort)(&mut session).await;
                continue;
            }
            HistoryReadPlan::AbortAndRefuseDriver(error) => {
                let _ = (transactions.abort)(&mut session).await;
                return Err(unavailable(format!("read admission history: {error}")));
            }
            HistoryReadPlan::AbortAndRefuseRecord(error) => {
                let _ = (transactions.abort)(&mut session).await;
                return Err(error);
            }
        }
    }
    Err(unavailable(
        "admission history snapshot exhausted the bounded retry budget".into(),
    ))
}

// formal: no decision — Carry the original error text in the StoreError envelope.
fn unavailable(message: String) -> StoreError {
    StoreError::Unavailable(message)
}
