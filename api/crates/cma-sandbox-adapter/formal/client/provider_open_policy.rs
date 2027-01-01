use cma_sandbox_adapter::{hosted_provider_open_policy::*, hosted_provider_endpoint_policy::ProviderMutationRoute, hosted_native_http_lane::NativeHttpLane};
use cma_runtime_wire::runtime_failure::capacity::RuntimeWorkloadClass;
use vstd::prelude::*;

verus! {

pub fn forget_open() {
    let unsent = forget_unadmitted_open(false,None,6);
    let stale = forget_unadmitted_open(true,Some(7),6);
    let equal = forget_unadmitted_open(true,Some(6),6);
    assert(unsent && stale && !equal); // checks forget_unadmitted_open_rule with provider_open_policy::forget_open in provider_open::original_dispatch_and_owner_admission
}

pub fn sandbox_scope() {
    let unscoped = open_uses_sandbox_owner(false,ProviderMutationRoute::Bootstrap);
    let prepare = open_uses_sandbox_owner(true,ProviderMutationRoute::PrepareResources);
    let stop = open_uses_sandbox_owner(true,ProviderMutationRoute::Stop);
    assert(unscoped && prepare && !stop); // checks open_sandbox_owner_rule with provider_open_policy::sandbox_scope in provider_open::original_dispatch_and_owner_admission
}

pub fn owner_router() {
    let supplied = open_owner_router(false,Some(7u64));
    let scoped = open_owner_router(true,Some(7u64));
    assert(supplied == Some(7) && scoped is None); // checks owner_router_rule with provider_open_policy::owner_router in provider_open::original_dispatch_and_owner_admission
}

pub fn owner_route() {
    let sandbox = open_owner_route(Some(7u64),false);
    let conflicting = open_owner_route(Some(7u64),true);
    let unscoped = open_owner_route(None::<u64>,true);
    assert(sandbox == OpenOwnerRoute::Sandbox(7) && conflicting is Refuse && unscoped is Unscoped); // checks open_owner_route_rule with provider_open_policy::owner_route in provider_open::original_dispatch_and_owner_admission
}

pub fn agent_receiver() {
    let exact = open_agent_receiver(Some("agent"),Some("agent"),true);
    let other = open_agent_receiver(Some("agent"),Some("other"),true);
    let unscoped = open_agent_receiver(None,None,false);
    let held_unscoped = open_agent_receiver(None,None,true);
    assert(exact == AgentReceiverRoute::Lease && other == AgentReceiverRoute::Refuse && unscoped == AgentReceiverRoute::Unscoped && held_unscoped == AgentReceiverRoute::Refuse); // checks open_agent_receiver_rule with provider_open_policy::agent_receiver in provider_open::original_dispatch_and_owner_admission
}

pub fn native_lane() {
    let close = open_native_lane(Some(ProviderMutationRoute::PurgeSlot("agent")),true,true);
    let ordinary = open_native_lane(Some(ProviderMutationRoute::PurgeSlot("agent")),true,false);
    let restore = open_native_lane(Some(ProviderMutationRoute::RestoreAndReopen),false,false);
    let notice = open_native_lane(None,true,true);
    assert(close == (NativeHttpLane::CloseAgent,RuntimeWorkloadClass::Control) && ordinary == (NativeHttpLane::Control,RuntimeWorkloadClass::Control) && restore == (NativeHttpLane::Control,RuntimeWorkloadClass::Continuity) && notice == (NativeHttpLane::Ownership,RuntimeWorkloadClass::Control)); // checks open_native_lane_rule with provider_open_policy::native_lane in provider_open::original_dispatch_and_owner_admission
}

pub fn reply_limit() {
    let mutation = open_response_limit(true);
    let notice = open_response_limit(false);
    assert(mutation == 402653184 && notice == 32768); // checks open_response_limit_rule with provider_open_policy::reply_limit in provider_open::original_dispatch_and_owner_admission
}

pub fn direct_receiver() {
    let address = open_direct_receiver_check(true, None, None);
    let token = open_direct_receiver_check(true, Some(true), None);
    let exact = open_direct_receiver_check(true, Some(true), Some(true));
    let wrong_receiver = open_direct_receiver_check(false, None, None);
    let wrong_address = open_direct_receiver_check(true, Some(false), None);
    let wrong_token = open_direct_receiver_check(true, Some(true), Some(false));
    assert(address is CheckAddress && token is CheckToken && exact is Accept && wrong_receiver is Refuse && wrong_address is Refuse && wrong_token is Refuse); // checks open_direct_receiver_rule with provider_open_policy::direct_receiver in provider_open::original_dispatch_and_owner_admission
}

pub fn close_lane_probe() {
    let stop = open_close_lane_probe(Some(ProviderMutationRoute::Stop), true);
    let purge = open_close_lane_probe(Some(ProviderMutationRoute::PurgeSlot("agent")), true);
    let disabled = open_close_lane_probe(Some(ProviderMutationRoute::Stop), false);
    let ordinary = open_close_lane_probe(Some(ProviderMutationRoute::Restart), true);
    assert(stop && purge && !disabled && !ordinary); // checks open_close_lane_probe_rule with provider_open_policy::close_lane_probe in provider_open::original_dispatch_and_owner_admission
}

}
