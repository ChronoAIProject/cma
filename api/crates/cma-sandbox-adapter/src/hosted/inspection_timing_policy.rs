#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inspection_timing_policy_spec.rs");

/// Return whether an inspection completed and whether its result succeeded.
#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    ensures inspection_trace_fields_rule(result, fields)
))]
pub fn inspection_trace_fields(result: Option<bool>) -> (bool, bool) {
    match result {
        None => (false, false),
        Some(succeeded) => (true, succeeded),
    }
}
