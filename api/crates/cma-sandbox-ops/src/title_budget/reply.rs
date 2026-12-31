//! Interpret the exact result from the deployment-wide title limiter.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reply_spec.rs");

// Rule — Admit only when the budget reports no retry. Report every store error as unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_budget_reply_rule(observed, unavailable, result)))]
pub fn title_budget_reply<S, E>(observed: &Result<Option<u64>, S>, unavailable: E) -> Result<bool, E> {
    match observed {
        Ok(retry) => Ok(retry.is_none()),
        Err(_) => Err(unavailable),
    }
}
