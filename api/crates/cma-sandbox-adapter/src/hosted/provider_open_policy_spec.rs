verus! {

pub open spec fn forget_unadmitted_open_rule(dispatched: bool, stale: Option<u64>, request: u64, forget: bool) -> bool {
    forget <==> !dispatched || (stale is Some && stale->Some_0 > request)
}
pub open spec fn open_sandbox_owner_rule(scoped: bool, route: ProviderMutationRoute<'_>, allowed: bool) -> bool {
    allowed <==> !scoped || route is PrepareResources
}
pub open spec fn owner_router_rule<T>(has_owner: bool, router: Option<T>, result: Option<T>) -> bool {
    result == if has_owner { None } else { router }
}
pub open spec fn open_owner_route_rule<T>(sandbox: Option<T>, authority: bool, result: OpenOwnerRoute<T>) -> bool {
    match result {
        OpenOwnerRoute::Sandbox(header) => sandbox == Some(header) && !authority,
        OpenOwnerRoute::Unscoped => sandbox is None,
        OpenOwnerRoute::Refuse => sandbox is Some && authority,
    }
}
pub open spec fn open_agent_receiver_rule(slot: Option<&str>, owner: Option<&str>, authority: bool, result: AgentReceiverRoute) -> bool {
    let exact = slot is Some && owner is Some && slot->Some_0@ == owner->Some_0@;
    match result {
        AgentReceiverRoute::Lease => authority && exact,
        AgentReceiverRoute::Unscoped => !authority,
        AgentReceiverRoute::Refuse => authority && !exact,
    }
}
pub open spec fn open_native_lane_rule(route: Option<ProviderMutationRoute<'_>>, close_lane: bool, authority: bool, result: (NativeHttpLane,RuntimeWorkloadClass)) -> bool {
    result == match route {
        Some(ProviderMutationRoute::Stop) | Some(ProviderMutationRoute::PurgeSlot(_)) => {
            let lane = if close_lane && authority { NativeHttpLane::CloseAgent } else { NativeHttpLane::Control };
            (lane,RuntimeWorkloadClass::Control)
        },
        Some(ProviderMutationRoute::Restart) | Some(ProviderMutationRoute::RestoreAndReopen) => (NativeHttpLane::Control,RuntimeWorkloadClass::Continuity),
        None => (NativeHttpLane::Ownership,RuntimeWorkloadClass::Control),
        _ => (NativeHttpLane::Control,RuntimeWorkloadClass::Ordinary),
    }
}
pub open spec fn open_response_limit_rule(mutation: bool, limit: usize) -> bool {
    limit == if mutation { 402653184usize } else { 32768usize }
}
pub open spec fn open_direct_receiver_rule(receiver: bool, address: Option<bool>, token: Option<bool>, result: DirectReceiverCheck) -> bool {
    &&& (result is CheckAddress) == (receiver && address is None)
    &&& (result is CheckToken) == (receiver && address == Some(true) && token is None)
    &&& (result is Accept) == (receiver && address == Some(true) && token == Some(true))
    &&& (result is Refuse) == (!receiver || address == Some(false) || address == Some(true) && token == Some(false))
}

pub open spec fn open_close_lane_probe_rule(route: Option<ProviderMutationRoute<'_>>, enabled: bool, observe: bool) -> bool {
    observe <==> enabled && route is Some && (route->0 is Stop || route->0 is PurgeSlot)
}

}
