use super::*;
use std::future::Future;

pub(in super::super) enum BatchCommit {
    Committed,
    Retry(mongodb::error::Error),
}

pub(in super::super) async fn resolve_batch_commit<F, Fut>(
    outcome: CommitOutcome,
    diagnostic: &mut RenewalDiagnostic<'_>,
    confirm_unknown: F,
) -> Result<BatchCommit, OwnershipError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<bool, OwnershipError>>,
{
    match outcome {
        CommitOutcome::Committed => Ok(BatchCommit::Committed),
        CommitOutcome::Retry(error) => {
            diagnostic.driver_error(&error);
            Ok(BatchCommit::Retry(error))
        }
        CommitOutcome::Unknown(error) => {
            diagnostic.driver_error(&error);
            if confirm_unknown().await? {
                Ok(BatchCommit::Committed)
            } else {
                Err(unavailable(error))
            }
        }
        CommitOutcome::Failed(error) => {
            diagnostic.driver_error(&error);
            Err(unavailable(error))
        }
    }
}

pub(in super::super) fn finalize_batch_renewal(
    result: Result<Result<RenewalBatch, OwnershipError>, tokio::time::error::Elapsed>,
    diagnostic: &mut RenewalDiagnostic<'_>,
) -> Result<RenewalBatch, OwnershipError> {
    diagnostic.finish(match &result {
        Ok(Err(OwnershipError::Unavailable(_))) => Some("store_unavailable"),
        Err(_) => Some("transaction_deadline"),
        _ => None,
    });
    let batch =
        result.map_err(|_| unavailable("Agent ownership batch exceeded its deadline"))??;
    if matches!(batch, RenewalBatch::Committed(_)) {
        metrics::counter!("cma_agent_ownership_batch_confirmed_total").increment(1);
    }
    Ok(batch)
}
