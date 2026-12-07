//! Transaction retry and publication for Warm Pool v2 stores.
use std::{future::Future, pin::Pin};

use mongodb::ClientSession;

use super::{MongoWarmPoolV2Store, WarmPoolV2StoreError};
use crate::{
    store::{
        outbox_debts::WriterError,
        sandbox_mongo::{
            commit_transaction, is_transient, start_read_first_transaction, transient_retry_delay,
            CommitOutcome, TRANSACTION_ATTEMPTS,
        },
        transaction_terminal::{GuardedTerminal as _, KillOnDrop},
    },
    telemetry::evidence::{Stamp, TxnWindow},
};

fn is_transient_store_error(error: &WarmPoolV2StoreError) -> bool {
    match error {
        WarmPoolV2StoreError::Mongo(error)
        | WarmPoolV2StoreError::Outbox(WriterError::Mongo(error)) => is_transient(error),
        _ => false,
    }
}

async fn retry_sleep(attempt: usize) {
    let delay = transient_retry_delay(attempt);
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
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
        for attempt in 0..TRANSACTION_ATTEMPTS {
            let mut session = self.client.start_session().await?;
            start_read_first_transaction(&mut session).await?;
            let cleanup = KillOnDrop::arm(&session);
            let started = Stamp::now();
            let outcome = body(&mut session, &&()).await;
            cleanup.disarm();
            match outcome {
                Ok(value) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => {
                        let committed = Stamp::now();
                        return Ok((value, TxnWindow { started, committed }));
                    }
                    CommitOutcome::Retry(error) if attempt + 1 < TRANSACTION_ATTEMPTS => {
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
                    if is_transient_store_error(&error) && attempt + 1 < TRANSACTION_ATTEMPTS =>
                {
                    let _ = session.abort_guarded().await;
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
    /// `aggregate: 1` barrier RTT. Returning `Ok(None)` cleanly aborts the
    /// transaction with zero committed state so the caller may run its
    /// sequential fallback path.
    pub(super) async fn run_snapshot_tx_fast<'env, T, F>(
        &'env self,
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
        for attempt in 0..TRANSACTION_ATTEMPTS {
            let mut session = self.client.start_session().await?;
            start_read_first_transaction(&mut session).await?;
            let cleanup = KillOnDrop::arm(&session);
            let outcome = body(&mut session, &&()).await;
            cleanup.disarm();
            match outcome {
                Ok(Some(value)) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(Some(value)),
                    CommitOutcome::Retry(error) if attempt + 1 < TRANSACTION_ATTEMPTS => {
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
                    if is_transient_store_error(&error) && attempt + 1 < TRANSACTION_ATTEMPTS =>
                {
                    let _ = session.abort_guarded().await;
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
