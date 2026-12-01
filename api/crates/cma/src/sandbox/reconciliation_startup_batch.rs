//! Admit a bounded number of binding operations and drain every admitted mutation.
use std::future::Future;

use futures_util::{stream::FuturesUnordered, StreamExt};

pub(in crate::sandbox::reconciliation) struct Report<E> {
    pub(in crate::sandbox::reconciliation) started: usize,
    pub(in crate::sandbox::reconciliation) settled: usize,
    pub(in crate::sandbox::reconciliation) deferred: usize,
    pub(in crate::sandbox::reconciliation) peak: usize,
    pub(in crate::sandbox::reconciliation) error: Option<E>,
}

pub(in crate::sandbox::reconciliation) async fn run<T, E, F, Fut>(
    items: impl IntoIterator<Item = T>,
    limit: usize,
    stopping: impl Fn() -> bool,
    mut operation: F,
) -> Report<E>
where
    F: FnMut(T) -> Fut,
    Fut: Future<Output = Result<bool, E>>,
{
    assert!(limit > 0);
    let mut items = items.into_iter();
    let mut active = FuturesUnordered::new();
    let mut report = Report {
        started: 0,
        settled: 0,
        deferred: 0,
        peak: 0,
        error: None,
    };
    loop {
        // An observed error permanently closes admission, including while draining.
        while report.error.is_none() && active.len() < limit && !stopping() {
            let Some(item) = items.next() else { break };
            active.push(operation(item));
            report.started += 1;
            report.peak = report.peak.max(active.len());
        }
        let Some(result) = active.next().await else {
            break;
        };
        report.settled += 1;
        match result {
            Ok(false) => report.deferred += 1,
            Ok(true) => {}
            Err(error) if report.error.is_none() => report.error = Some(error),
            Err(_) => {}
        }
    }
    report
}

#[cfg(test)]
#[path = "reconciliation_startup_batch_tests.rs"]
pub(in crate::sandbox::reconciliation) mod tests;
