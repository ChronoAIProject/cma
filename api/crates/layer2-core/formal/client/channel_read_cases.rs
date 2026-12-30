use cma_types::resource_access::{AccessError, ResourceCapability};
use layer2_core::sandbox::channel_usage::{
    channel_read_disclosure, channel_read_plan, channel_requested_capability,
};
use vstd::prelude::*;

verus! {

pub fn check_channel_requested_capability(page: Option<u32>) {
    let requested = channel_requested_capability(&page);
    let summary = channel_requested_capability(&None::<u32>);
    let history = channel_requested_capability(&Some(17u32));
    assert(((requested is ManageBridge && page is Some)
        || (requested is ViewDetails && page is None))
        && summary is ViewDetails && history is ManageBridge); // checks channel_requested_capability_rule with check_channel_requested_capability in sandbox::store::memory::agent_admission_tests::channel_usage::service_tests::channel_usage_service_conceals_binding_and_actor_ids_from_shared_readers
}

pub fn check_channel_read_plan(page: Option<u32>, manage: bool) {
    let result = channel_read_plan(manage, page);
    let ghost planned = result;
    let summary = channel_read_plan(false, None::<u32>);
    let owner_summary = channel_read_plan(true, None::<u32>);
    let history = channel_read_plan(true, Some(17u32));
    let refused = channel_read_plan(false, Some(17u32));
    let ghost exact = match planned {
        Ok(plan) => plan.history == page && ((plan.capability is ManageBridge) == manage)
            && (manage || (plan.capability is ViewDetails && page is None)),
        Err(error) => (error is Forbidden) && !manage && (page is Some),
    };
    assert(exact
        && summary is Ok && summary->Ok_0.capability is ViewDetails
        && owner_summary is Ok && owner_summary->Ok_0.capability is ManageBridge
        && history is Ok && history->Ok_0.history == Some(17u32)
        && refused == Err(AccessError::Forbidden)); // checks channel_read_plan_rule with check_channel_read_plan in sandbox::store::memory::agent_admission_tests::channel_usage::service_tests::channel_usage_service_conceals_binding_and_actor_ids_from_shared_readers
}

pub fn check_channel_read_disclosure(capability: ResourceCapability, active: u32, history: Option<u32>) {
    let result = channel_read_disclosure(capability, active, history);
    let broad = channel_read_disclosure(ResourceCapability::ViewDetails, 11u32, Some(17u32));
    let narrow = channel_read_disclosure(ResourceCapability::ManageBridge, 11u32, Some(17u32));
    let owner_summary = channel_read_disclosure(ResourceCapability::ManageBridge, 11u32, None::<u32>);
    assert(((result.0 == Some(active) && result.1 == history) == (capability is ManageBridge))
        && (capability is ManageBridge || (result.0 is None && result.1 is None))
        && broad == (None, None) && narrow == (Some(11u32), Some(17u32))
        && owner_summary == (Some(11u32), None)); // checks channel_read_disclosure_rule with check_channel_read_disclosure in sandbox::store::memory::agent_admission_tests::channel_usage::service_tests::channel_usage_service_conceals_binding_and_actor_ids_from_shared_readers
}

}
