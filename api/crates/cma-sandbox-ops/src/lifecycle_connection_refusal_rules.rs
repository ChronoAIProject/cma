//! Preserve the connection requirement with its exact service list.

use cma_types::ServiceId;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_connection_refusal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleConnectionFailure {
    ConnectionsRequired(Vec<ServiceId>),
    SetupRequired,
    Unavailable(String),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleConnectionRefusal {
    Services(Vec<ServiceId>),
    Setup(&'static str),
    Unavailable,
}

// Rule — Preserve every original required service in order, apply the single setup prerequisite only to SetupRequired and keep provider errors private.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_connection_refusal_rule(error, result)))]
pub fn lifecycle_connection_refusal(
    error: LifecycleConnectionFailure,
) -> LifecycleConnectionRefusal {
    match error {
        LifecycleConnectionFailure::ConnectionsRequired(services) => {
            LifecycleConnectionRefusal::Services(services)
        }
        LifecycleConnectionFailure::SetupRequired => {
            LifecycleConnectionRefusal::Setup("cma-credentials")
        }
        LifecycleConnectionFailure::Unavailable(_) => LifecycleConnectionRefusal::Unavailable,
    }
}
