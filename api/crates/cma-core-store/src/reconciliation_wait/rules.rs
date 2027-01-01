//! Pure decision of the bounded wait.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How a reconciliation stood when its wait ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReconciliationEnd<T, E> {
    Finished(T),
    Stopped(E),
    Late,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReconciliationAnswer<T, E> {
    Result(T),
    /// Nothing runs any more, and the stored result was not read.
    Lost(E),
    /// The task is not cancelled. The caller gets no result.
    RunsOn,
}

/// Rule — Only a finished reconciliation gives its result. One that stopped early gives its error, and a late one runs on and gives neither.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures reconciliation_answer_rule(end, answer)))]
pub fn reconciliation_answer<T, E>(end: ReconciliationEnd<T, E>) -> ReconciliationAnswer<T, E> {
    match end {
        ReconciliationEnd::Finished(result) => ReconciliationAnswer::Result(result),
        ReconciliationEnd::Stopped(error) => ReconciliationAnswer::Lost(error),
        ReconciliationEnd::Late => ReconciliationAnswer::RunsOn,
    }
}
