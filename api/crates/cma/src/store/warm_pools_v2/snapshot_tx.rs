//! Transaction retry and publication for Warm Pool v2 stores.
use std::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use cma_pools::transaction_retry::{pool_retry_allowed, pool_retry_delay, PoolRetryDelay};
use mongodb::{
    error::{ErrorKind, WriteFailure},
    ClientSession,
};

use super::{MongoWarmPoolV2Store, WarmPoolV2StoreError};
use crate::{
    store::{
        outbox_debts::WriterError,
        sandbox_mongo::{
            commit_transaction, is_confirmed_body_retry, is_transient,
            start_read_first_transaction, transient_retry_delay, CommitOutcome,
            TRANSACTION_ATTEMPTS,
        },
        transaction_terminal::{GuardedSession, GuardedTerminal as _},
    },
    telemetry::evidence::{Stamp, TxnWindow},
};

/// Three sub-millisecond/low-millisecond retries ahead of the standard
/// exponential backoff window so brief `sandboxes` write-lock contention with
/// concurrent credential issuance resolves inside the 5 ms Txn-1/Txn-2 budget
/// without shrinking the sustained-contention retry budget.
const WARM_POOL_TXN_ATTEMPTS: usize = TRANSACTION_ATTEMPTS + 3;
const WRITE_CONFLICT: i32 = 112;

fn mongo_error(error: &WarmPoolV2StoreError) -> Option<&mongodb::error::Error> {
    match error {
        WarmPoolV2StoreError::Mongo(error)
        | WarmPoolV2StoreError::Outbox(WriterError::Mongo(error)) => Some(error),
        _ => None,
    }
}

fn is_transient_store_error(error: &WarmPoolV2StoreError) -> bool {
    mongo_error(error).is_some_and(is_transient)
}

fn is_retryable_window_store_error(error: &WarmPoolV2StoreError) -> bool {
    mongo_error(error).is_some_and(is_confirmed_body_retry)
}

/// True when MongoDB explicitly aborted the transaction with `WriteConflict`
/// (`112`) and `TransientTransactionError` (never `UnknownTransactionCommitResult`).
///
/// The server has already discarded the transaction and released all locks before
/// sending this reply, so dropping `ClientSession` lets the driver clean up the
/// session handle asynchronously without paying an extra `abortTransaction` RTT
/// on the critical retry path.
fn is_confirmed_write_conflict(error: &WarmPoolV2StoreError) -> bool {
    let Some(mongo) = mongo_error(error) else {
        return false;
    };
    if !is_transient(mongo) {
        return false;
    }
    match mongo.kind.as_ref() {
        ErrorKind::Command(command) => command.code == WRITE_CONFLICT,
        ErrorKind::Write(WriteFailure::WriteError(write)) => write.code == WRITE_CONFLICT,
        ErrorKind::BulkWrite(bulk) => bulk
            .write_errors
            .values()
            .any(|write| write.code == WRITE_CONFLICT),
        _ => false,
    }
}

// formal: blocked — Read the original shared counter only for the two jitter delays. | AtomicU64 and Duration | pool_retry_delay selects the delay or exact standard offset, and PoolRetryJitter::micros converts the fetched counter. | store::warm_pools_v2::snapshot_tx::tests::warm_pool_retry_delay_uses_sub_ms_jitter_before_standard_backoff
fn warm_pool_retry_delay(attempt: usize) -> Duration {
    static JITTER: AtomicU64 = AtomicU64::new(0);
    match pool_retry_delay(attempt) {
        PoolRetryDelay::Immediate => Duration::ZERO,
        PoolRetryDelay::Jitter(delay) => {
            Duration::from_micros(delay.micros(JITTER.fetch_add(1, Ordering::Relaxed)))
        }
        PoolRetryDelay::Standard(attempt) => transient_retry_delay(attempt),
    }
}

async fn retry_sleep(attempt: usize) {
    let delay = warm_pool_retry_delay(attempt);
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
}

async fn release_transient_session(mut session: ClientSession, error: &WarmPoolV2StoreError) {
    if is_confirmed_write_conflict(error) {
        drop(session);
    } else {
        let _ = session.abort_guarded().await;
    }
}

impl MongoWarmPoolV2Store {
    /// Run `body` in a snapshot transaction, retrying transient failures.
    /// The second argument only bounds every session borrow `'a` by
    /// `'env`, so the body's future may borrow `self` and the caller's
    /// locals for the whole transaction.
    pub(super) async fn run_snapshot_tx<'env, T, F>(
        &'env self,
        body: F,
    ) -> Result<T, WarmPoolV2StoreError>
    where
        F: for<'a> FnMut(
            &'a mut ClientSession,
            &'a &'env (),
        ) -> Pin<
            Box<dyn Future<Output = Result<T, WarmPoolV2StoreError>> + Send + 'a>,
        >,
    {
        Ok(self.run_snapshot_tx_window(body).await?.0)
    }

    /// [`Self::run_snapshot_tx`], also returning the winning attempt's window.
    pub(super) async fn run_snapshot_tx_window<'env, T, F>(
        &'env self,
        mut body: F,
    ) -> Result<(T, TxnWindow), WarmPoolV2StoreError>
    where
        F: for<'a> FnMut(
            &'a mut ClientSession,
            &'a &'env (),
        ) -> Pin<
            Box<dyn Future<Output = Result<T, WarmPoolV2StoreError>> + Send + 'a>,
        >,
    {
        for attempt in 0..WARM_POOL_TXN_ATTEMPTS {
            let mut session = self.client.start_session().await?;
            start_read_first_transaction(&mut session).await?;
            let mut session = GuardedSession::new(session, true);
            let started = Stamp::now();
            let outcome = body(&mut session, &&()).await;
            let mut session = session.disarm();
            match outcome {
                Ok(value) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => {
                        let committed = Stamp::now();
                        return Ok((value, TxnWindow { started, committed }));
                    }
                    CommitOutcome::Retry(error)
                        if pool_retry_allowed(attempt, WARM_POOL_TXN_ATTEMPTS, true) =>
                    {
                        let _ = session.abort_guarded().await;
                        retry_sleep(attempt).await;
                        tracing::debug!(
                            attempt = attempt + 1,
                            %error,
                            "retrying warm_pool_v2 transaction commit"
                        );
                    }
                    CommitOutcome::Retry(error)
                    | CommitOutcome::Unknown(error)
                    | CommitOutcome::Failed(error) => {
                        return Err(WarmPoolV2StoreError::Mongo(error));
                    }
                },
                Err(error)
                    if pool_retry_allowed(
                        attempt,
                        WARM_POOL_TXN_ATTEMPTS,
                        is_retryable_window_store_error(&error),
                    ) =>
                {
                    release_transient_session(session, &error).await;
                    retry_sleep(attempt).await;
                    tracing::debug!(
                        attempt = attempt + 1,
                        %error,
                        "retrying transient warm_pool_v2 transaction"
                    );
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
            }
        }
        Err(WarmPoolV2StoreError::Unavailable(
            "warm_pool_v2 transaction exhausted retries".into(),
        ))
    }

    /// Run a speculative fast-path snapshot transaction without the extra
    /// `aggregate: 1` barrier RTT. When `folded_work_fence` is true, the caller
    /// folded `work_publication::folded_sandbox_fence` directly into its
    /// `bulk_write` so no separate `fence_current` RTT is needed. Returning
    /// `Ok(None)` cleanly aborts the transaction with zero committed state.
    pub(super) async fn run_snapshot_tx_fast<'env, T, F>(
        &'env self,
        folded_work_fence: bool,
        mut body: F,
    ) -> Result<Option<T>, WarmPoolV2StoreError>
    where
        F: for<'a> FnMut(
            &'a mut ClientSession,
            &'a &'env (),
        ) -> Pin<
            Box<dyn Future<Output = Result<Option<T>, WarmPoolV2StoreError>> + Send + 'a>,
        >,
    {
        for attempt in 0..WARM_POOL_TXN_ATTEMPTS {
            let mut session = self.client.start_session().await?;
            if folded_work_fence || !crate::store::work_publication::is_scoped() {
                session
                    .start_transaction()
                    .read_concern(mongodb::options::ReadConcern::snapshot())
                    .write_concern(mongodb::options::WriteConcern::majority())
                    .await?;
            } else {
                start_read_first_transaction(&mut session).await?;
            }
            let mut session = GuardedSession::new(session, true);
            let outcome = body(&mut session, &&()).await;
            let mut session = session.disarm();
            match outcome {
                Ok(Some(value)) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(Some(value)),
                    CommitOutcome::Retry(error)
                        if pool_retry_allowed(attempt, WARM_POOL_TXN_ATTEMPTS, true) =>
                    {
                        let _ = session.abort_guarded().await;
                        retry_sleep(attempt).await;
                        tracing::debug!(
                            attempt = attempt + 1,
                            %error,
                            "retrying fast warm_pool_v2 transaction commit"
                        );
                    }
                    CommitOutcome::Retry(error)
                    | CommitOutcome::Unknown(error)
                    | CommitOutcome::Failed(error) => {
                        return Err(WarmPoolV2StoreError::Mongo(error));
                    }
                },
                Ok(None) => {
                    let _ = session.abort_guarded().await;
                    return Ok(None);
                }
                Err(error)
                    if pool_retry_allowed(
                        attempt,
                        WARM_POOL_TXN_ATTEMPTS,
                        is_transient_store_error(&error),
                    ) =>
                {
                    release_transient_session(session, &error).await;
                    retry_sleep(attempt).await;
                    tracing::debug!(
                        attempt = attempt + 1,
                        %error,
                        "retrying transient fast warm_pool_v2 transaction"
                    );
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
            }
        }
        Err(WarmPoolV2StoreError::Unavailable(
            "warm_pool_v2 transaction exhausted retries".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use mongodb::{
        bson,
        error::{
            CommandError, Error, WriteConcernError, TRANSIENT_TRANSACTION_ERROR,
            UNKNOWN_TRANSACTION_COMMIT_RESULT,
        },
    };

    use super::*;

    fn synthetic_command_error(code: i32, code_name: &str, labels: &[&str]) -> Error {
        let concern: WriteConcernError = bson::deserialize_from_document(bson::doc! {
            "code": code,
            "codeName": code_name,
            "errmsg": "synthetic",
            "errorLabels": labels,
        })
        .unwrap();
        let command: CommandError = bson::deserialize_from_document(bson::doc! {
            "code": code,
            "codeName": code_name,
            "errmsg": "synthetic",
        })
        .unwrap();
        let mut error = Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)));
        *error.kind = ErrorKind::Command(command);
        error
    }

    #[test]
    fn warm_pool_retry_delay_uses_sub_ms_jitter_before_standard_backoff() {
        assert_eq!(warm_pool_retry_delay(0), Duration::ZERO);
        for _ in 0..16 {
            let first = warm_pool_retry_delay(1);
            assert!(
                (Duration::from_micros(100)..Duration::from_micros(400)).contains(&first),
                "attempt 1 delay out of 0.1..0.4ms bounds: {first:?}"
            );
            let second = warm_pool_retry_delay(2);
            assert!(
                (Duration::from_micros(250)..Duration::from_micros(750)).contains(&second),
                "attempt 2 delay out of 0.25..0.75ms bounds: {second:?}"
            );
        }
        let third = warm_pool_retry_delay(3);
        assert!(
            (Duration::from_millis(10)..Duration::from_millis(18)).contains(&third),
            "attempt 3 delay out of 10..18ms bounds: {third:?}"
        );
        let fourth = warm_pool_retry_delay(4);
        assert!(
            (Duration::from_millis(20)..Duration::from_millis(28)).contains(&fourth),
            "attempt 4 delay out of 20..28ms bounds: {fourth:?}"
        );
    }

    #[test]
    fn confirmed_write_conflict_requires_code_112_and_confirmed_transient_label() {
        let unlabeled = synthetic_command_error(WRITE_CONFLICT, "WriteConflict", &[]);
        assert!(!is_confirmed_write_conflict(&WarmPoolV2StoreError::Mongo(
            unlabeled
        )));

        let confirmed = synthetic_command_error(
            WRITE_CONFLICT,
            "WriteConflict",
            &[TRANSIENT_TRANSACTION_ERROR],
        );
        assert!(is_confirmed_write_conflict(&WarmPoolV2StoreError::Mongo(
            confirmed
        )));

        let uncertain = synthetic_command_error(
            WRITE_CONFLICT,
            "WriteConflict",
            &[
                TRANSIENT_TRANSACTION_ERROR,
                UNKNOWN_TRANSACTION_COMMIT_RESULT,
            ],
        );
        assert!(!is_confirmed_write_conflict(&WarmPoolV2StoreError::Mongo(
            uncertain
        )));

        let other = synthetic_command_error(50, "MaxTimeMSExpired", &[TRANSIENT_TRANSACTION_ERROR]);
        assert!(!is_confirmed_write_conflict(&WarmPoolV2StoreError::Mongo(
            other
        )));
    }
}
