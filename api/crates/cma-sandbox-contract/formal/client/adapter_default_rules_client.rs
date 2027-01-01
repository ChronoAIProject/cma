use cma_sandbox_contract::adapter::default_rules::{
    inspection_route, native_census_port, provision_route, recovery_inspection_error,
    retained_context_admitted,
    InspectionRoute, ProvisionRoute,
};
use vstd::prelude::*;

verus! {

pub fn check_provision_route() {
    let funded_without_generation = provision_route(true, 0);
    assert(funded_without_generation == ProvisionRoute::Funded); // checks provision_route_rule with adapter_default_rules_client::check_provision_route in adapter_defaults::provision_only_dispatches_the_unfunded_initial_generation
    let missing = provision_route(false, 0);
    assert(missing == ProvisionRoute::MissingGeneration);
    let initial = provision_route(false, 1);
    assert(initial == ProvisionRoute::InitialGeneration);
    let later = provision_route(false, 2);
    assert(later == ProvisionRoute::LaterGeneration);
}

pub fn check_retained_context() {
    let missing = retained_context_admitted(0);
    assert(!missing); // checks retained_context_rule with adapter_default_rules_client::check_retained_context in adapter_defaults::retained_context_needs_an_operation_sequence
    let admitted = retained_context_admitted(12);
    assert(admitted);
}

pub fn check_inspection_route() {
    let stopped = [b's', b't', b'o', b'p', b'p', b'e', b'd'];
    assert(stopped@.len() == 7);
    assert(stopped@[0] == b's');
    let invalid = inspection_route("handle", ("sandbox", 5), "handle", ("sandbox", 5), &stopped, true);
    assert(invalid == InspectionRoute::Refuse); // checks inspection_route_rule with adapter_default_rules_client::check_inspection_route in adapter_defaults::inspection_refuses_before_consulting_status
    let running = [b'R', b'u', b'n', b'n', b'i', b'n', b'g'];
    assert(running@ =~= seq![b'R', b'u', b'n', b'n', b'i', b'n', b'g']);
    let retained = inspection_route("handle", ("sandbox", 5), "handle", ("sandbox", 5), &running, true);
    assert(retained == InspectionRoute::ReadStatus);
    let transient = inspection_route("handle", ("sandbox", 5), "handle", ("sandbox", 5), &running, false);
    assert(transient == InspectionRoute::Observation);
}


pub fn check_native_census_port() {
    let absent = native_census_port::<usize>(None);
    assert(absent matches Err(message) && message@ == "native Sandbox census is unavailable"@); // checks native_census_port_rule with adapter_default_rules_client::check_native_census_port in adapter_defaults::optional_pool_port_preserves_the_original_census
    let selected = native_census_port(Some(29usize));
    assert(selected == Ok(29));
}


pub fn check_recovery_inspection_error() {
    let absent = recovery_inspection_error::<usize>(None);
    assert(absent matches Err(message) && message@ == "original runtime recovery evidence is incomplete or changed"@); // checks recovery_inspection_error_rule with adapter_default_rules_client::check_recovery_inspection_error in adapter_defaults::recovery_inspection_preserves_the_original_error
    let retained = recovery_inspection_error(Some(19usize));
    assert(retained == Ok(19));
}

}
