verus! {
pub open spec fn native_runtime_prefix(handle: Seq<u8>) -> bool {
    handle.len() >= 14 && handle.subrange(0, 14) =~= b"agent-sandbox:"@
}
pub open spec fn native_runtime_handle_rule(handle: Seq<u8>, native: bool) -> bool {
    native <==> native_runtime_prefix(handle)
}
pub open spec fn home_route_rule(home_native: bool, runtime_native: bool, scoped: bool, legacy: Option<bool>, route: HomeRoute) -> bool {
    let mismatch = home_native != runtime_native;
    &&& (route == HomeRoute::Allowed <==> !mismatch || (!scoped && legacy == Some(true)))
    &&& (route == HomeRoute::ObserveLegacy <==> mismatch && !scoped && legacy is None)
    &&& (route == HomeRoute::Refused <==> mismatch && (scoped || legacy == Some(false)))
}
pub open spec fn batch_provider_routes_rule(handles: Seq<&[u8]>, routes: (bool,bool)) -> bool {
    &&& (routes.0 <==> exists|i:int| 0 <= i < handles.len() && !native_runtime_prefix((#[trigger] handles[i])@))
    &&& (routes.1 <==> exists|i:int| 0 <= i < handles.len() && native_runtime_prefix((#[trigger] handles[i])@))
}
pub open spec fn binding_headroom_rule(previous: usize, observed: usize, result: usize) -> bool {
    result <= previous && result <= observed && (result == previous || result == observed)
}
pub open spec fn native_assignment_headroom_rule(limit: usize, assigned: usize, result: usize) -> bool {
    &&& (assigned >= limit ==> result == 0)
    &&& (assigned < limit ==> result as int + assigned as int == limit as int)
}
pub open spec fn journaled_create_route_rule(guarded: bool, support: Option<bool>, route: CreateRoute) -> bool {
    &&& (route == CreateRoute::Allowed <==> !guarded || support == Some(true))
    &&& (route == CreateRoute::ObserveJournalSupport <==> guarded && support is None)
    &&& (route == CreateRoute::Refused <==> guarded && support == Some(false))
}
pub open spec fn funding_route_rule<Handle>(funded: Option<u64>, existing: Option<&Handle>, route: FundingRoute<'_, Handle>) -> bool {
    match (funded, existing) {
        (None, _) => route is NoDeadline,
        (Some(_), None) => route is Allocate,
        (Some(_), Some(handle)) => match route {
            FundingRoute::Existing(actual) => actual == handle,
            _ => false,
        },
    }
}
pub open spec fn provider_existence_rule<E>(configured: bool, result: Option<&Result<bool,E>>, observed: ProviderExistence<'_, E>) -> bool {
    match result {
        Some(result) => match observed {
            ProviderExistence::Observed(actual) => actual == result,
            _ => false,
        },
        None => if configured { observed is Pending } else { observed is Unconfigured },
    }
}
pub open spec fn existence_found<E>(observed: ProviderExistence<'_, E>) -> bool {
    matches!(observed, ProviderExistence::Observed(Ok(true)))
}
pub open spec fn existence_failed<E>(observed: ProviderExistence<'_, E>) -> bool {
    matches!(observed, ProviderExistence::Observed(Err(_)))
}
pub open spec fn runtime_existence_rule<E>(native: ProviderExistence<'_, E>, legacy: ProviderExistence<'_, E>, plan: ExistencePlan) -> bool {
    let observe_native = native is Pending;
    let found_native = existence_found(native);
    let observe_legacy = !observe_native && !found_native && legacy is Pending;
    let found_legacy = !observe_native && !found_native && existence_found(legacy);
    let settled = !observe_native && !observe_legacy && !found_native && !found_legacy;
    let error_legacy = settled && existence_failed(legacy);
    let error_native = settled && !existence_failed(legacy) && existence_failed(native);
    let unsupported = native is Unconfigured && legacy is Unconfigured;
    &&& (plan == ExistencePlan::ObserveNative <==> observe_native)
    &&& (plan == ExistencePlan::ObserveLegacy <==> observe_legacy)
    &&& (plan == ExistencePlan::Found <==> found_native || found_legacy)
    &&& (plan == ExistencePlan::ReturnNativeError <==> error_native)
    &&& (plan == ExistencePlan::ReturnLegacyError <==> error_legacy)
    &&& (plan == ExistencePlan::Unsupported <==> unsupported)
    &&& (plan == ExistencePlan::Absent <==> settled && !unsupported && !error_native && !error_legacy)
}

pub open spec fn configured_provider_rule<T>(native: bool, legacy: Option<T>, agent_sandbox: Option<T>, selected: Option<T>) -> bool {
    selected == if native { agent_sandbox } else { legacy }
}
}
