//! Preserve exact open mutation dispatch and attachment cleanup routing.
use super::native_http_lane::NativeHttpLane;
use super::provider_endpoint_policy::ProviderMutationRoute;
use cma_runtime_wire::runtime_failure::capacity::RuntimeWorkloadClass;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_open_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(forget => ensures forget_unadmitted_open_rule(dispatched, stale_fence, request_fence, forget)))]
pub fn forget_unadmitted_open(
    dispatched: bool,
    stale_fence: Option<u64>,
    request_fence: u64,
) -> bool {
    !dispatched || matches!(stale_fence, Some(current) if current > request_fence)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures open_sandbox_owner_rule(scoped, route, allowed)))]
pub fn open_uses_sandbox_owner(scoped: bool, route: ProviderMutationRoute<'_>) -> bool {
    !scoped || matches!(route, ProviderMutationRoute::PrepareResources)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_router_rule(has_owner, router, result)))]
pub fn open_owner_router<T>(has_owner: bool, router: Option<T>) -> Option<T> {
    if has_owner {
        None
    } else {
        router
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenOwnerRoute<Header> {
    Sandbox(Header),
    Unscoped,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_owner_route_rule(sandbox, authority, result)))]
pub fn open_owner_route<T>(sandbox: Option<T>, authority: bool) -> OpenOwnerRoute<T> {
    match (sandbox, authority) {
        (Some(header), false) => OpenOwnerRoute::Sandbox(header),
        (None, _) => OpenOwnerRoute::Unscoped,
        (Some(_), true) => OpenOwnerRoute::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentReceiverRoute {
    Lease,
    Unscoped,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_agent_receiver_rule(slot, owner, authority, result)))]
pub fn open_agent_receiver(
    slot: Option<&str>,
    owner: Option<&str>,
    authority: bool,
) -> AgentReceiverRoute {
    if !authority {
        return AgentReceiverRoute::Unscoped;
    }
    match (slot, owner) {
        (Some(slot), Some(owner)) if slot == owner => AgentReceiverRoute::Lease,
        _ => AgentReceiverRoute::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_native_lane_rule(route, close_lane, authority, result)))]
pub fn open_native_lane(
    route: Option<ProviderMutationRoute<'_>>,
    close_lane: bool,
    authority: bool,
) -> (NativeHttpLane, RuntimeWorkloadClass) {
    use NativeHttpLane as Lane;
    use ProviderMutationRoute as Mutation;
    use RuntimeWorkloadClass as Work;
    match route {
        Some(Mutation::Stop | Mutation::PurgeSlot(_)) => {
            let lane = if close_lane && authority {
                Lane::CloseAgent
            } else {
                Lane::Control
            };
            (lane, Work::Control)
        }
        Some(Mutation::Restart | Mutation::RestoreAndReopen) => (Lane::Control, Work::Continuity),
        None => (Lane::Ownership, Work::Control),
        _ => (Lane::Control, Work::Ordinary),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures open_response_limit_rule(mutation, limit)))]
pub fn open_response_limit(mutation: bool) -> usize {
    if mutation {
        384 * 1024 * 1024
    } else {
        32 * 1024
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectReceiverCheck {
    Refuse,
    CheckAddress,
    CheckToken,
    Accept,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_direct_receiver_rule(receiver, address, token, result)))]
pub fn open_direct_receiver_check(receiver: bool, address: Option<bool>, token: Option<bool>) -> DirectReceiverCheck {
    use DirectReceiverCheck::*;
    if !receiver {
        return Refuse;
    }
    match (address, token) {
        (None, _) => CheckAddress,
        (Some(false), _) => Refuse,
        (Some(true), None) => CheckToken,
        (Some(true), Some(true)) => Accept,
        (Some(true), Some(false)) => Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(observe => ensures open_close_lane_probe_rule(route, enabled, observe)))]
pub fn open_close_lane_probe(route: Option<ProviderMutationRoute<'_>>, enabled: bool) -> bool {
    enabled && matches!(route, Some(ProviderMutationRoute::Stop | ProviderMutationRoute::PurgeSlot(_)))
}
