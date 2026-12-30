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
