//! Admit a bounded number of binding operations and drain every admitted mutation.
use std::future::Future;

use crate::operation_rules::{
    batch_slot, startup_batch_limit, startup_batch_prefix, startup_batch_settled,
    startup_batch_started,
};

use futures_util::{stream::FuturesUnordered, StreamExt};

pub struct Report<E> {
    pub started: usize,
    pub settled: usize,
    pub deferred: usize,
    pub peak: usize,
    pub settled_prefix: usize,
    pub error: Option<E>,
}

// formal: blocked — FuturesUnordered and the shutdown callback are external. batch_slot, startup_batch_limit, startup_batch_started, startup_batch_settled and startup_batch_prefix supply the admission and report decisions. | startup_batch::retains_the_first_error_and_reports_the_contiguous_success_prefix
pub async fn run<T, E, F, Fut>(
    items: impl IntoIterator<Item = T>,
    limit: usize,
    stopping: impl Fn() -> bool,
    mut operation: F,
) -> Report<E>
where
    F: FnMut(T) -> Fut,
    Fut: Future<Output = Result<bool, E>>,
{
    assert!(
        startup_batch_limit(limit),
        "startup binding concurrency limit must be positive"
    );
    let mut items = items.into_iter().enumerate();
    let mut active = FuturesUnordered::new();
    let mut succeeded = Vec::new();
    let mut report = Report {
        started: 0,
        settled: 0,
        deferred: 0,
        peak: 0,
        settled_prefix: 0,
        error: None,
    };
    loop {
        // An observed error permanently closes admission, including while draining.
        while batch_slot(report.error.is_some(), active.len(), limit) && !stopping() {
            let Some((index, item)) = items.next() else {
                break;
            };
            let operation = operation(item);
            active.push(async move { (index, operation.await) });
            (report.started, report.peak) =
                startup_batch_started(report.started, report.peak, active.len())
                    .expect("startup binding admission count fits in usize");
            succeeded.push(false);
        }
        let Some((index, result)) = active.next().await else {
            break;
        };
        let completion =
            startup_batch_settled(report.settled, report.deferred, report.error.take(), result)
                .expect("startup binding settlement counts fit in usize");
        report.settled = completion.settled;
        report.deferred = completion.deferred;
        report.error = completion.error;
        succeeded[index] = completion.succeeded;
    }
    report.settled_prefix = startup_batch_prefix(&succeeded);
    report
}

#[cfg(test)]
#[path = "reconciliation_startup_batch_tests.rs"]
mod tests;
