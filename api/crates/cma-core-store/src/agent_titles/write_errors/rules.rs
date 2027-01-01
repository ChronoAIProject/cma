//! Which error a title reconciliation reports.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A reconciliation reports the title error. A driver error becomes the given error without private detail.
#[cfg_attr(verus_keep_ghost, verus_spec(reported => ensures title_reconciliation_error_rule(observed, unavailable, reported)))]
pub fn title_reconciliation_error<E, D>(observed: Result<E, D>, unavailable: E) -> E {
    match observed {
        Ok(error) => error,
        Err(_) => unavailable,
    }
}
