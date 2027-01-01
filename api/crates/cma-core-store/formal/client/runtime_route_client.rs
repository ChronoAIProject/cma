use cma_core_store::sandbox_storage::runtime_route::rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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

pub fn check_runtime_backend(runtime_id: &str) {
    let backend = runtime_backend(runtime_id);
    let ghost bytes = runtime_id.spec_bytes();
    let ghost named = bytes.len() >= 14 && bytes[0] == b'a' && bytes[1] == b'g' && bytes[2] == b'e' && bytes[3] == b'n' && bytes[4] == b't' && bytes[5] == b'-' && bytes[6] == b's' && bytes[7] == b'a' && bytes[8] == b'n' && bytes[9] == b'd' && bytes[10] == b'b' && bytes[11] == b'o' && bytes[12] == b'x' && bytes[13] == b':';
    proof {
        // Name each byte of the prefix, so that the rule and the written bytes meet.
        let prefix = seq![b'a', b'g', b'e', b'n', b't', b'-', b's', b'a', b'n', b'd', b'b', b'o', b'x', b':'];
        assert(prefix[0] == b'a' && prefix[1] == b'g' && prefix[2] == b'e' && prefix[3] == b'n' && prefix[4] == b't' && prefix[5] == b'-' && prefix[6] == b's');
        assert(prefix[7] == b'a' && prefix[8] == b'n' && prefix[9] == b'd' && prefix[10] == b'b' && prefix[11] == b'o' && prefix[12] == b'x' && prefix[13] == b':');
        assert(named ==> forall |i: int| 0 <= i < 14 ==> bytes[i] == #[trigger] prefix[i]);
    }
    assert((backend is AgentSandbox <==> named) && (backend is Opensandbox <==> !named)); // checks runtime_backend_rule with runtime_route_client::check_runtime_backend in runtime_route::only_the_exact_first_bytes_name_agent_sandbox
}

pub fn check_allocation_choice(agent_sandbox: bool) {
    let first = allocation_choice(Backend::AgentSandbox);
    let second = allocation_choice(Backend::Opensandbox);
    let again = allocation_choice(allocation_backend(agent_sandbox));
    assert(first && !second && again == agent_sandbox); // checks allocation_choice_rule with runtime_route_client::check_allocation_choice in runtime_route::each_provider_stands_for_the_choice_that_selects_it
}

}
