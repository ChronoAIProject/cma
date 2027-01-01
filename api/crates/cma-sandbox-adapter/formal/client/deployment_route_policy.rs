use cma_sandbox_adapter::deployment_route_policy::*;
use vstd::prelude::*;

verus! {
pub fn check_model_route(reaches: &[String])
    requires list_contains(reaches@, "chrono-llm-public"@), list_contains(reaches@, "chrono-llm"@),
{
    let managed = model_route(true, "/api/v1/proxy/s/chrono-llm", reaches);
    let foreign = model_route(false, "/api/v1/proxy/s/chrono-llm", reaches);
    assert(managed == ModelRoute::Public && foreign == ModelRoute::Keep); // checks model_route_rule with check_model_route in deployment_route_policy::managed_origin_and_reserved_environment_use_exact_inputs
}

pub fn check_environment_entry(name: &[u8], value: &[u8])
    requires name@.len() == 0,
{
    let reserved = environment_entry(true, name, value);
    let malformed = environment_entry(false, name, value);
    assert(reserved == EnvironmentEntry::Reserved && malformed == EnvironmentEntry::Invalid); // checks environment_entry_rule with check_environment_entry in deployment_route_policy::managed_origin_and_reserved_environment_use_exact_inputs
}
}
