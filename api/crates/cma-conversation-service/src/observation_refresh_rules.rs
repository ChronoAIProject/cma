//! Admit only the original observer's exact refresh row.

use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_refresh_rules_spec.rs");

pub type ObservationToken<'a> = (&'a str, &'a str, &'a str, u64);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationRefresh {
    Revoke,
    Renew,
    InspectSnapshot,
}

// Rule — A matching token and a positive window admit renewal. Only a successful renewal admits the snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_refresh_rule(original, returned, window, renewed, &result)))]
pub fn observation_refresh(
    original: ObservationToken<'_>,
    returned: ObservationToken<'_>,
    window: Ordering,
    renewed: Option<bool>,
) -> ObservationRefresh {
    if original.0 != returned.0
        || original.1 != returned.1
        || original.2 != returned.2
        || original.3 != returned.3
        || !matches!(window, Ordering::Less)
    {
        return ObservationRefresh::Revoke;
    }
    match renewed {
        None => ObservationRefresh::Renew,
        Some(true) => ObservationRefresh::InspectSnapshot,
        Some(false) => ObservationRefresh::Revoke,
    }
}
