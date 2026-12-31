use crate::sandbox_metrics::{MetricsError, Result};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_deadline_rule_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationDeadlineOutcome<T> {
    pub result: Result<T>,
    pub trace_timeout: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_deadline_rule(output, result)))]
pub fn allocation_deadline_outcome<T>(output: Option<Result<T>>) -> AllocationDeadlineOutcome<T> {
    match output {
        Some(result) => AllocationDeadlineOutcome {
            result,
            trace_timeout: false,
        },
        None => AllocationDeadlineOutcome {
            result: Err(MetricsError::Unavailable),
            trace_timeout: true,
        },
    }
}
