use super::{unavailable, CaptureStore, ClientSession, SandboxStoreError, TransactionEventError};
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::{
    allocated_project::ProjectCommit,
    measured_transaction::{
        run_measured_transaction, MeasuredTransactionBodyError, MeasuredTransactionError,
    },
};
use futures_util::future::BoxFuture;
use mongodb::error::Error as MongoError;

// formal: core — Supply the caller's original transaction body and work authority to the guarded Usage commit. | cma_usage::measured_transaction_rules::measured_transaction_finish
pub(super) async fn run<T: Send + 'static, C: Sync, F>(
    store: &CaptureStore,
    context: C,
    mut body: F,
) -> Result<T, SandboxStoreError>
where
    F: for<'a> FnMut(
        &'a C,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<T, TransactionEventError>>,
{
    run_measured_transaction(
        store,
        context,
        |context, session| {
            let attempt = body(context, session);
            Box::pin(async move {
                attempt.await.map_err(|error| match error {
                    TransactionEventError::Domain(error) => {
                        MeasuredTransactionBodyError::Domain(error)
                    }
                    TransactionEventError::Driver(error) => {
                        MeasuredTransactionBodyError::Driver(error)
                    }
                })
            })
        },
        commit_measured,
    )
    .await
    .map_err(|error| match error {
        MeasuredTransactionError::Domain(error) => error,
        MeasuredTransactionError::Unavailable => unavailable("measured transaction unavailable"),
        MeasuredTransactionError::Conflict => SandboxStoreError::Conflict,
    })
}

// formal: core — Carry the live work authority into the spawned MongoDB terminal and forward its checked commit outcome. | cma_kit_mongo::transactions::rules::commit_step
pub(super) async fn commit_measured(
    mut session: ClientSession,
) -> Result<ProjectCommit<MongoError>, MeasuredTransactionError<SandboxStoreError>> {
    let authorities = layer2_core::sandbox::store::WorkAuthority::current()
        .map_err(MeasuredTransactionError::Domain)?;
    // Task locals do not cross spawn; retain and check the admitted chain.
    let outcome = tokio::spawn(async move {
        for authority in authorities {
            if let Err(error) = authority.deadline() {
                let _ = session.abort_guarded().await;
                return CommitOutcome::Failed(MongoError::custom(error));
            }
        }
        commit_transaction(&mut session).await
    })
    .await
    .map_err(|_| MeasuredTransactionError::Unavailable)?;
    Ok(match outcome {
        CommitOutcome::Committed => ProjectCommit::Committed,
        CommitOutcome::Retry(_) => ProjectCommit::Retry,
        CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
            ProjectCommit::Failed(error)
        }
    })
}
