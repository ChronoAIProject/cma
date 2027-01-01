//! Drive terminal worker effects through the original storage and settlement callbacks.

use std::future::Future;

use crate::lifecycle_worker_terminal_rules::{
    worker_failed_bootstrap, worker_failure_fence, worker_failure_receipt, worker_quota_requeue,
    WorkerFailureFence, WorkerFailureReceipt,
};

#[derive(Debug, PartialEq, Eq)]
pub enum WorkerFailureWritten {
    Terminal,
    Requeued,
}

// formal: blocked — Attempt retained-bootstrap cleanup, then exact fresh quota retry, and otherwise publish the original qualified receipt. | Store, cleanup and receipt writer | worker_failed_bootstrap, worker_quota_requeue, worker_failure_receipt | lifecycle_readiness::worker_terminal_effects_keep_cleanup_quota_and_receipt_order
pub async fn settle_worker_failure<'a, S, Q, E, Retire, Retry, Write>(
    cleanup: (Option<&str>, &str, Option<&'a S>),
    quota: (bool, Option<Q>),
    retire: impl FnOnce(&'a S) -> Retire,
    requeue: impl FnOnce() -> Retry,
    metadata_enabled: impl FnOnce() -> bool,
    write: impl FnOnce(WorkerFailureReceipt<Q>) -> Write,
) -> Result<WorkerFailureWritten, E>
where
    Retire: Future<Output = Result<bool, E>>,
    Retry: Future<Output = Result<bool, E>>,
    Write: Future<Output = Result<(), E>>,
{
    let (detail, generic, store) = cleanup;
    if let Some(store) = worker_failed_bootstrap(detail, generic, store) {
        if retire(store).await? {
            return Ok(WorkerFailureWritten::Terminal);
        }
    }
    let (fresh, quota) = quota;
    if worker_quota_requeue(fresh, quota.as_ref()) && requeue().await? {
        return Ok(WorkerFailureWritten::Requeued);
    }
    write(worker_failure_receipt(quota, metadata_enabled())).await?;
    Ok(WorkerFailureWritten::Terminal)
}

// formal: blocked — Use the original fenced writer only on an admitted witness. Fall back to the same operation-only writer only on explicit no-write or absent custody. | MongoDB writers | worker_failure_fence | lifecycle_readiness::worker_terminal_effects_keep_cleanup_quota_and_receipt_order
pub async fn write_worker_terminal<'a, F, E, Fenced, OperationOnly>(
    fence: Option<&'a F>,
    quota: bool,
    writer_enabled: impl FnOnce() -> bool,
    fenced: impl FnOnce(&'a F) -> Fenced,
    operation_only: impl FnOnce() -> OperationOnly,
) -> Result<(), E>
where
    Fenced: Future<Output = Result<bool, E>>,
    OperationOnly: Future<Output = Result<(), E>>,
{
    let admitted = match worker_failure_fence(fence, quota) {
        WorkerFailureFence::OperationOnly => None,
        WorkerFailureFence::ReadAvailability(fence) => writer_enabled().then_some(fence),
        WorkerFailureFence::Settle(fence) => Some(fence),
    };
    if let Some(fence) = admitted {
        if fenced(fence).await? {
            return Ok(());
        }
    }
    operation_only().await
}
