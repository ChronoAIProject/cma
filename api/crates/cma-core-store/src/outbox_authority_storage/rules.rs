//! Which stored evidence of a cleanup debt may be used.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Take a stored record only when none was found before it. A second one is never taken.
#[cfg_attr(verus_keep_ghost, verus_spec(taken => ensures sole_evidence_rule(*found, next, taken)))]
pub fn sole_evidence<F, N>(found: &Option<F>, next: N) -> Option<N> {
    if found.is_some() {
        return None;
    }
    Some(next)
}
