//! Drive standalone numbered Sandbox execution while renewing its admitted lease.

use std::{future::Future, pin::Pin, time::Duration};

use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, Outcome};
use cma_sandbox_domain::lease::ActiveOpLease;
use futures_util::future::BoxFuture;

use super::receiver_acquisition_rules::worker_renewal_result;

// formal: blocked — Race the original execution against a two-second wait and carry each renewed lease to the next Store call. | Tokio time and Store future | worker_renewal_result | receiver_incarnation::standalone_execution_keeps_renewal_and_dispatch_results
pub async fn run_standalone_execution<Store, DispatchError, StoreError>(
    mut current: OperationContext,
    mut run: Pin<Box<impl Future<Output = Result<Outcome, DispatchError>>>>,
    store: &Store,
    mut renew: impl for<'a> FnMut(
        &'a Store,
        &'a OperationContext,
    ) -> BoxFuture<'a, Result<Confirmed<ActiveOpLease>, StoreError>>,
) -> Result<Result<Outcome, DispatchError>, StoreError> {
    loop {
        tokio::select! {
            completed = &mut run => return Ok(completed),
            () = tokio::time::sleep(Duration::from_secs(2)) => {
                match worker_renewal_result(renew(store, &current).await?) {
                    Ok(lease) => current.lease = lease,
                    Err(outcome) => return Ok(Ok(outcome)),
                }
            }
        }
    }
}
