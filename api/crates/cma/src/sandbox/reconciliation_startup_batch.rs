//! Admit a bounded number of binding operations and drain every admitted mutation.
use std::{collections::BTreeSet, future::Future};

use futures_util::{stream::FuturesUnordered, StreamExt};

pub(in crate::sandbox::reconciliation) struct Report<E> {
    pub(in crate::sandbox::reconciliation) started: usize,
    pub(in crate::sandbox::reconciliation) settled: usize,
    pub(in crate::sandbox::reconciliation) deferred: usize,
    pub(in crate::sandbox::reconciliation) peak: usize,
    pub(in crate::sandbox::reconciliation) settled_prefix: usize,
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
    let mut items = items.into_iter().enumerate();
    let mut active = FuturesUnordered::new();
    let mut settled = BTreeSet::new();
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
        while report.error.is_none() && active.len() < limit && !stopping() {
            let Some((index, item)) = items.next() else {
                break;
            };
            let operation = operation(item);
            active.push(async move { (index, operation.await) });
            report.started += 1;
            report.peak = report.peak.max(active.len());
        }
        let Some((index, result)) = active.next().await else {
            break;
        };
        report.settled += 1;
        match result {
            Ok(false) => report.deferred += 1,
            Ok(true) => {
                settled.insert(index);
                while settled.remove(&report.settled_prefix) {
                    report.settled_prefix += 1;
                }
            }
            Err(error) if report.error.is_none() => report.error = Some(error),
            Err(_) => {}
        }
    }
    report
}

#[cfg(test)]
#[path = "reconciliation_startup_batch_tests.rs"]
pub(in crate::sandbox::reconciliation) mod tests;
