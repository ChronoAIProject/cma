//! Effect selection for maintenance receipt readback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Read the exact Sandbox identified by the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures maintenance_readback_query_rule(sandbox, read)))]
pub fn maintenance_readback_query(sandbox: &str) -> (&'static str, &str) {
    ("_id", sandbox)
}

/// Rule — Proceed with the original event only when the observed aggregate exactly matches the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(confirm =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
    ensures maintenance_readback_event_rule(expected, observed, event, equal, confirm)
))]
pub fn maintenance_readback_event<'a, T, W, F: Fn(&'a T, &'a T) -> bool>(
    expected: &'a T,
    observed: Option<&'a T>,
    event: Option<W>,
    equal: F,
) -> Option<W> {
    match observed {
        Some(observed) if equal(observed, expected) => event,
        _ => None,
    }
}
