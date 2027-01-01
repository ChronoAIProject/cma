use cma_sandbox_adapter::runtime_route_policy::*;
use vstd::prelude::*;

verus! {
pub fn check_native_runtime_handle(handle: &[u8])
    requires native_runtime_prefix(handle@),
{
    let native = native_runtime_handle(handle);
    let absent = native_runtime_handle(&[]);
    assert(native && !absent); // checks native_runtime_handle_rule with check_native_runtime_handle in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}
pub fn check_home_route() {
    let pending = home_route(true, false, false, None);
    let scoped = home_route(true, false, true, Some(true));
    let accepted = home_route(true, false, false, Some(true));
    assert(pending == HomeRoute::ObserveLegacy && scoped == HomeRoute::Refused && accepted == HomeRoute::Allowed); // checks home_route_rule with check_home_route in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}
pub fn check_batch_provider_routes(handles: &[&[u8]])
    requires exists|i:int| 0 <= i < handles@.len() && native_runtime_prefix((#[trigger] handles@[i])@),
        exists|i:int| 0 <= i < handles@.len() && !native_runtime_prefix((#[trigger] handles@[i])@),
{
    let both = batch_provider_routes(handles);
    assert(both == (true, true)); // checks batch_provider_routes_rule with check_batch_provider_routes in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}
pub fn check_binding_headroom() {
    let smallest = binding_headroom(5, 2);
    assert(smallest == 2); // checks binding_headroom_rule with check_binding_headroom in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}
pub fn check_native_assignment_headroom() {
    let free = native_assignment_headroom(1024, 1023);
    let full = native_assignment_headroom(1024, 1024);
    let over = native_assignment_headroom(1024, 1025);
    let empty = native_assignment_headroom(1024, 0);
    assert(free == 1 && full == 0 && over == 0 && empty == 1024); // checks native_assignment_headroom_rule with check_native_assignment_headroom in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}
pub fn check_journaled_create_route() {
    let guarded = journaled_create_route(true, None);
    let plain = journaled_create_route(false, None);
    let refused = journaled_create_route(true, Some(false));
    assert(guarded == CreateRoute::ObserveJournalSupport && plain == CreateRoute::Allowed && refused == CreateRoute::Refused); // checks journaled_create_route_rule with check_journaled_create_route in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}
pub fn check_funding_route() {
    let funded = funding_route(Some(0), Some(&7u64));
    let no_deadline = funding_route(None, Some(&7u64));
    assert(matches!(funded, FundingRoute::Existing(value) if *value == 7u64) && no_deadline is NoDeadline); // checks funding_route_rule with check_funding_route in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}
pub fn check_provider_existence() {
    let pending = provider_existence::<u64>(true, None);
    let missing = provider_existence::<u64>(false, None);
    assert(pending is Pending && missing is Unconfigured); // checks provider_existence_rule with check_provider_existence in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}
pub fn check_runtime_existence() {
    let native_error: Result<bool,u64> = Err(1);
    let legacy_error: Result<bool,u64> = Err(2);
    let native_found: Result<bool,u64> = Ok(true);
    let legacy_absent: Result<bool,u64> = Ok(false);
    let first = runtime_existence(ProviderExistence::Observed(&native_found), ProviderExistence::Pending);
    let last_error = runtime_existence(ProviderExistence::Observed(&native_error), ProviderExistence::Observed(&legacy_error));
    let retained = runtime_existence(ProviderExistence::Observed(&native_error), ProviderExistence::Observed(&legacy_absent));
    assert(first == ExistencePlan::Found && last_error == ExistencePlan::ReturnLegacyError && retained == ExistencePlan::ReturnNativeError); // checks runtime_existence_rule with check_runtime_existence in runtime_route_policy::provider_routes_keep_original_authority_and_read_order
}

pub fn check_configured_provider() {
    let missing = configured_provider(true, Some(1u64), None);
    let native = configured_provider(true, Some(1u64), Some(2u64));
    let legacy = configured_provider(false, Some(1u64), Some(2u64));
    assert(missing is None && native == Some(2u64) && legacy == Some(1u64)); // checks configured_provider_rule with check_configured_provider in runtime_route_policy::configured_provider_keeps_the_persisted_route
}
}
