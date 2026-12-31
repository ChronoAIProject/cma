use crate::store::runtime_activity::activity_ids_ordered;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_step_spec.rs");

/// Only the historical lifecycle worker's failures and completions affect its retry clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecycleRetryStep {
    Failed,
    Completed,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_retry_step_rule(tag, kind, result)))]
pub fn lifecycle_retry_step(tag: Option<&str>, kind: Option<&str>) -> LifecycleRetryStep {
    let (Some(tag), Some(kind)) = (tag, kind) else {
        return LifecycleRetryStep::Other;
    };
    if kind != "run_lifecycle_operation" {
        return LifecycleRetryStep::Other;
    }
    if tag == "work_step_failed" {
        LifecycleRetryStep::Failed
    } else if tag == "work_step_completed" {
        LifecycleRetryStep::Completed
    } else {
        LifecycleRetryStep::Other
    }
}

/// Traverse newest to oldest. A completed step or an older timestamp stops the
/// scan. Otherwise each failure replaces the later one already observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_retry_selection_rule(admitted, appended, step, index, prior, result)))]
pub fn lifecycle_retry_selection(
    admitted: &[u8],
    appended: &[u8],
    step: LifecycleRetryStep,
    index: usize,
    prior: Option<usize>,
) -> (bool, Option<usize>) {
    if activity_ids_ordered(appended, admitted)
        || matches!(step, LifecycleRetryStep::Completed)
    {
        return (false, prior);
    }
    match step {
        LifecycleRetryStep::Failed => (true, Some(index)),
        _ => (true, prior),
    }
}
