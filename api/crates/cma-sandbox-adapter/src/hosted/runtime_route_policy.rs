use super::runtime_routing_backend_ingress::{admitted_runtime_route, AdmittedRuntimeRoute};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_route_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(native => ensures native_runtime_handle_rule(handle@, native)))]
pub fn native_runtime_handle(handle: &[u8]) -> bool {
    matches!(admitted_runtime_route(true, handle), AdmittedRuntimeRoute::AgentSandbox)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeRoute {
    Allowed,
    ObserveLegacy,
    Refused,
}

/// A different retained provider can be accepted only through the original
/// legacy authority of an unscoped Home.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures home_route_rule(home_native, runtime_native, scoped, legacy, route)))]
pub fn home_route(home_native: bool, runtime_native: bool, scoped: bool, legacy: Option<bool>) -> HomeRoute {
    if home_native == runtime_native {
        return HomeRoute::Allowed;
    }
    if scoped {
        return HomeRoute::Refused;
    }
    match legacy {
        None => HomeRoute::ObserveLegacy,
        Some(true) => HomeRoute::Allowed,
        Some(false) => HomeRoute::Refused,
    }
}

/// Select every provider used by the entire input batch.
#[cfg_attr(verus_keep_ghost, verus_spec(routes => ensures batch_provider_routes_rule(handles@, routes)))]
pub fn batch_provider_routes(handles: &[&[u8]]) -> (bool, bool) {
    let mut legacy = false;
    let mut native = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= handles.len(),
            legacy <==> exists|i:int| 0 <= i < index && !native_runtime_prefix((#[trigger] handles@[i])@),
            native <==> exists|i:int| 0 <= i < index && native_runtime_prefix((#[trigger] handles@[i])@),
        decreases handles.len() - index,
    ))]
    while index < handles.len() {
        if native_runtime_handle(handles[index]) {
            native = true;
        } else {
            legacy = true;
        }
        index += 1;
    }
    (legacy, native)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_headroom_rule(previous, observed, result)))]
pub fn binding_headroom(previous: usize, observed: usize) -> usize {
    previous.min(observed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_assignment_headroom_rule(limit, assigned, result)))]
pub fn native_assignment_headroom(limit: usize, assigned: usize) -> usize {
    if assigned < limit {
        limit - assigned
    } else {
        0
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateRoute {
    Allowed,
    ObserveJournalSupport,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures journaled_create_route_rule(guarded, support, route)))]
pub fn journaled_create_route(guarded: bool, support: Option<bool>) -> CreateRoute {
    if !guarded {
        return CreateRoute::Allowed;
    }
    match support {
        None => CreateRoute::ObserveJournalSupport,
        Some(true) => CreateRoute::Allowed,
        Some(false) => CreateRoute::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FundingRoute<'a, Handle> {
    NoDeadline,
    Existing(&'a Handle),
    Allocate,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures funding_route_rule(funded, existing, route)))]
pub fn funding_route<'a, Handle>(funded: Option<u64>, existing: Option<&'a Handle>) -> FundingRoute<'a, Handle> {
    if funded.is_none() {
        return FundingRoute::NoDeadline;
    }
    match existing {
        Some(handle) => FundingRoute::Existing(handle),
        None => FundingRoute::Allocate,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProviderExistence<'a, E> {
    Unconfigured,
    Pending,
    Observed(&'a Result<bool, E>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(observed => ensures provider_existence_rule(configured, result, observed)))]
pub fn provider_existence<E>(configured: bool, result: Option<&Result<bool, E>>) -> ProviderExistence<'_, E> {
    match (configured, result) {
        (_, Some(result)) => ProviderExistence::Observed(result),
        (true, None) => ProviderExistence::Pending,
        (false, None) => ProviderExistence::Unconfigured,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExistencePlan {
    Unsupported,
    ObserveNative,
    ObserveLegacy,
    Found,
    Absent,
    ReturnNativeError,
    ReturnLegacyError,
}

/// Restore the original native-first read, stop on presence, and return
/// the last observed error when neither configured provider reports presence.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures runtime_existence_rule(native, legacy, plan)))]
pub fn runtime_existence<E>(native: ProviderExistence<'_, E>, legacy: ProviderExistence<'_, E>) -> ExistencePlan {
    match native {
        ProviderExistence::Pending => return ExistencePlan::ObserveNative,
        ProviderExistence::Observed(Ok(true)) => return ExistencePlan::Found,
        _ => {}
    }
    match legacy {
        ProviderExistence::Pending => ExistencePlan::ObserveLegacy,
        ProviderExistence::Observed(Ok(true)) => ExistencePlan::Found,
        ProviderExistence::Observed(Err(_)) => ExistencePlan::ReturnLegacyError,
        _ => match native {
            ProviderExistence::Observed(Err(_)) => ExistencePlan::ReturnNativeError,
            ProviderExistence::Unconfigured if matches!(legacy, ProviderExistence::Unconfigured) => ExistencePlan::Unsupported,
            _ => ExistencePlan::Absent,
        },
    }
}

/// A persisted route resolves exactly its selected provider, including absent configuration.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures configured_provider_rule(native, legacy, agent_sandbox, selected)))]
pub fn configured_provider<T>(native: bool, legacy: Option<T>, agent_sandbox: Option<T>) -> Option<T> {
    if native { agent_sandbox } else { legacy }
}
