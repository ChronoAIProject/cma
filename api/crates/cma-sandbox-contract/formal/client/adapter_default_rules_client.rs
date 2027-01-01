use cma_sandbox_contract::adapter::default_rules::{
    inspection_route, provision_route, retained_context_admitted, InspectionRoute, ProvisionRoute,
};
use vstd::prelude::*;

verus! {

pub fn check_provision_route() {
    let funded_without_generation = provision_route(true, 0);
    assert(funded_without_generation == ProvisionRoute::Funded); // checks provision_route_rule with adapter_default_rules_client::check_provision_route in adapter_defaults::provision_only_dispatches_the_unfunded_initial_generation
    assert(provision_route(false, 0) == ProvisionRoute::MissingGeneration);
    assert(provision_route(false, 1) == ProvisionRoute::InitialGeneration);
    assert(provision_route(false, 2) == ProvisionRoute::LaterGeneration);
}

pub fn check_retained_context() {
    let missing = retained_context_admitted(0);
    assert(!missing); // checks retained_context_rule with adapter_default_rules_client::check_retained_context in adapter_defaults::retained_context_needs_an_operation_sequence
    assert(retained_context_admitted(12));
}

pub fn check_inspection_route() {
    let stopped = b"stopped";
    assert(stopped@.len() == 7);
    assert(stopped@[0] == b's');
    let invalid = inspection_route("handle", ("sandbox", 5), "handle", ("sandbox", 5), stopped, true);
    assert(invalid == InspectionRoute::Refuse); // checks inspection_route_rule with adapter_default_rules_client::check_inspection_route in adapter_defaults::inspection_refuses_before_consulting_status
    let running = b"Running";
    assert(running@ =~= seq![b'R', b'u', b'n', b'n', b'i', b'n', b'g']);
    assert(inspection_route("handle", ("sandbox", 5), "handle", ("sandbox", 5), running, true) == InspectionRoute::ReadStatus);
    assert(inspection_route("handle", ("sandbox", 5), "handle", ("sandbox", 5), running, false) == InspectionRoute::Observation);
}

}
