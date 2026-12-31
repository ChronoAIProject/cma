//! Qualify the stored ordinary claim and optional acquisition deadline.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures held_work_fence_rule(holder, fence, result)))]
pub fn held_work_fence(holder: &str, fence: u64) -> Option<i64> {
    if holder.is_empty() || fence == 0 || fence > i64::MAX as u64 {
        None
    } else {
        Some(fence as i64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquisitionDeadline {
    Due,
    Future(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_deadline_rule(until, result)))]
pub fn acquisition_deadline(until: Option<i64>) -> AcquisitionDeadline {
    match until {
        Some(until) => AcquisitionDeadline::Future(until),
        None => AcquisitionDeadline::Due,
    }
}
