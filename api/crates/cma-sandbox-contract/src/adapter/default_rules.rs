//! Decisions shared by the default SandboxAdapter drivers.

use crate::runtime::state::is_running;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("default_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProvisionRoute {
    Funded,
    MissingGeneration,
    InitialGeneration,
    LaterGeneration,
}

// Rule — Refuse funded creation first, then distinguish zero, initial and later generations.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures provision_route_rule(funded, generation, route)))]
pub fn provision_route(funded: bool, generation: u64) -> ProvisionRoute {
    if funded {
        ProvisionRoute::Funded
    } else {
        match generation {
            0 => ProvisionRoute::MissingGeneration,
            1 => ProvisionRoute::InitialGeneration,
            _ => ProvisionRoute::LaterGeneration,
        }
    }
}

// Rule — A retained context reconnect needs the original nonzero operation sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures retained_context_rule(sequence, admitted)))]
pub fn retained_context_admitted(sequence: u64) -> bool {
    sequence != 0
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectionRoute {
    Refuse,
    Observation,
    ReadStatus,
}

// Rule — Accept only the exact running runtime before selecting the retained Home status read.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures inspection_route_rule(
    request_handle, request_scope, observed_handle, observed_scope, state, has_home, route,
)))]
pub fn inspection_route(
    request_handle: &str,
    request_scope: (&str, u64),
    observed_handle: &str,
    observed_scope: (&str, u64),
    state: &[u8],
    has_home: bool,
) -> InspectionRoute {
    if observed_handle != request_handle
        || observed_scope.0 != request_scope.0
        || observed_scope.1 != request_scope.1
        || !is_running(state)
    {
        return InspectionRoute::Refuse;
    }
    if has_home {
        InspectionRoute::ReadStatus
    } else {
        InspectionRoute::Observation
    }
}

// Rule — Return the exact offered native census port or the original refusal for absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_census_port_rule(port, result)))]
pub fn native_census_port<T>(port: Option<T>) -> Result<T, &'static str> {
    port.ok_or("native Sandbox census is unavailable")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const INCOMPLETE_RECOVERY_EVIDENCE: &str =
    "original runtime recovery evidence is incomplete or changed";

// Rule — Keep the original provider failure and use the exact incomplete-evidence message on absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_inspection_error_rule(provider_error, result)))]
pub fn recovery_inspection_error<T>(provider_error: Option<T>) -> Result<T, &'static str> {
    provider_error.ok_or(INCOMPLETE_RECOVERY_EVIDENCE)
}
