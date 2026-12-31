use cma_core_store::sandbox_storage::runtime_route::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_allocation_backend() {
    let chosen = allocation_backend(true);
    let other = allocation_backend(false);
    assert(chosen is AgentSandbox && other is Opensandbox); // checks allocation_backend_rule with runtime_route_client::check_allocation_backend in runtime_route::each_choice_has_one_provider_and_one_label
}

pub fn check_backend_label() {
    let first = backend_label(Backend::AgentSandbox);
    let second = backend_label(Backend::Opensandbox);
    assert(first@ == "agent-sandbox"@ && second@ == "opensandbox"@); // checks backend_label_rule with runtime_route_client::check_backend_label in runtime_route::each_choice_has_one_provider_and_one_label
}

pub fn check_recorded_backend(label: Option<&str>) {
    let backend = recorded_backend(label);
    let missing = recorded_backend(None);
    let ghost exact = missing is None
        && (backend is None ==> (label matches Some(text) ==> text@ != "agent-sandbox"@ && text@ != "opensandbox"@))
        && (backend == Some(Backend::AgentSandbox) ==> label is Some && label->0@ == "agent-sandbox"@)
        && (backend == Some(Backend::Opensandbox) ==> label is Some && label->0@ == "opensandbox"@);
    assert(exact); // checks recorded_backend_rule with runtime_route_client::check_recorded_backend in runtime_route::only_the_two_recorded_labels_name_a_provider
}

pub fn check_stored_generation() {
    let small = stored_generation(7);
    let last = stored_generation(9_223_372_036_854_775_807);
    let outside = stored_generation(9_223_372_036_854_775_808);
    assert(small == Some(7i64) && last == Some(i64::MAX) && outside is None); // checks stored_generation_rule with runtime_route_client::check_stored_generation in runtime_route::a_generation_outside_the_stored_width_is_refused
}

}
