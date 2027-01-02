//! Run a measured usage write on the original guarded transaction adapter.

use crate::{
    allocated_project::{ProjectionTransaction, PROJECTION_ATTEMPTS},
    allocated_project_rules::{projection_body_retry, projection_delay, ProjectCommit},
    measured_transaction_rules::measured_transaction_finish,
};
use futures_util::future::BoxFuture;
use mongodb::{error::Error as MongoError, ClientSession};
use std::{future::Future, time::Duration};

pub enum MeasuredTransactionBodyError<E> {
    Domain(E),
    Driver(MongoError),
}

pub enum MeasuredTransactionError<E> {
    Domain(E),
    Unavailable,
    Conflict,
}

// formal: core — Use the existing MongoDB transaction adapter and return the staged value only after its guarded commit. | measured_transaction_rules::measured_transaction_finish
pub async fn run_measured_transaction<T, C, E, B, M, F>(
    io: &impl ProjectionTransaction,
    context: C,
    mut body: B,
    commit: M,
) -> Result<T, MeasuredTransactionError<E>>
where
    T: Send + 'static,
    C: Sync,
    E: Send,
    B: for<'a> FnMut(
        &'a C,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<T, MeasuredTransactionBodyError<E>>>,
    M: Fn(ClientSession) -> F,
    F: Future<Output = Result<ProjectCommit<MongoError>, MeasuredTransactionError<E>>>,
{
    use MeasuredTransactionError::{Conflict, Domain, Unavailable};

    for attempt in 0..PROJECTION_ATTEMPTS {
        if let Some(delay) = projection_delay(attempt) {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let mut session = io.client().start_session().await.map_err(|_| Unavailable)?;
        io.start(&mut session).await.map_err(|_| Unavailable)?;
        let staged = match body(&context, &mut session).await {
            Ok(value) => value,
            Err(error) => {
                io.abort(&mut session).await;
                match error {
                    MeasuredTransactionBodyError::Domain(error) => return Err(Domain(error)),
                    MeasuredTransactionBodyError::Driver(error) => {
                        let (transient, duplicate) = io.retry_flags(&error);
                        if projection_body_retry(transient, duplicate) {
                            continue;
                        }
                        return Err(Unavailable);
                    }
                }
            }
        };
        let outcome = commit(session).await?;
        if let Some(result) = measured_transaction_finish(outcome, staged) {
            return result.map_err(|_| Unavailable);
        }
    }
    Err(Conflict)
}
