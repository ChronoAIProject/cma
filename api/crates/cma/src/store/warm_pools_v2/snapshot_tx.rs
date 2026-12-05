//! Transaction retry and publication for Warm Pool v2 stores.
use std::{future::Future, pin::Pin};

use mongodb::ClientSession;

use super::{MongoWarmPoolV2Store, WarmPoolV2StoreError};
use crate::{
    store::{
        sandbox_mongo::{
            commit_transaction, is_transient, start_transaction, transient_retry_delay,
            CommitOutcome, TRANSACTION_ATTEMPTS,
        },
        transaction_terminal::GuardedTerminal as _,
    },
    telemetry::evidence::{Stamp, TxnWindow},
};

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
        for attempt in 1..=TRANSACTION_ATTEMPTS {
            let mut session = self.client.start_session().await?;
            start_transaction(&mut session).await?;
            let started = Stamp::now();
            match body(&mut session, &&()).await {
                Ok(value) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => {
                        let committed = Stamp::now();
                        return Ok((value, TxnWindow { started, committed }));
                    }
                    CommitOutcome::Retry(error) if attempt < TRANSACTION_ATTEMPTS => {
                        let _ = session.abort_guarded().await;
                        tokio::time::sleep(transient_retry_delay(attempt)).await;
                        tracing::debug!(attempt, %error, "retrying warm_pool_v2 transaction commit");
                    }
                    CommitOutcome::Retry(error)
                    | CommitOutcome::Unknown(error)
                    | CommitOutcome::Failed(error) => {
                        return Err(WarmPoolV2StoreError::Mongo(error));
                    }
                },
                Err(WarmPoolV2StoreError::Mongo(error))
                    if is_transient(&error) && attempt < TRANSACTION_ATTEMPTS =>
                {
                    let _ = session.abort_guarded().await;
                    tokio::time::sleep(transient_retry_delay(attempt)).await;
                    tracing::debug!(attempt, %error, "retrying transient warm_pool_v2 transaction");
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
