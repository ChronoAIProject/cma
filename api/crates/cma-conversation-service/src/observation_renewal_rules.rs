//! Permit a renewal only while the current and proposed deadlines are live.

use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_renewal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationRenewal {
    Revoke,
    ObserveProposed,
    Renew,
}

// Rule — Sample the proposed deadline only while the retained lease is live. Both deadlines are strict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_renewal_rule(retained, proposed, &result)))]
pub fn observation_renewal(
    retained: Option<Ordering>,
    proposed: Option<Ordering>,
) -> ObservationRenewal {
    match (retained, proposed) {
        (Some(Ordering::Less), None) => ObservationRenewal::ObserveProposed,
        (Some(Ordering::Less), Some(Ordering::Less)) => ObservationRenewal::Renew,
        _ => ObservationRenewal::Revoke,
    }
}
