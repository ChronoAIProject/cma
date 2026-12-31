use cma_sandbox_contract::provider_selection::AgentProvider;

verus! {

pub fn check_provider_connections(provider: AgentProvider) {
    let routes = provider.connection_services();
    assert(routes.managed@ == "chrono-llm-public"@);
    assert(routes.legacy_managed@ == "chrono-llm"@); // checks provider_connections with check_provider_connections in boundary::values::provider_values_pin_admission_keys_in_order
    assert(routes.subscription@ == "cma:codex-subscription"@);
}

pub fn check_provider_environment(provider: AgentProvider) {
    let keys = provider.reserved_environment_names();
    assert(keys.len() == 2);
    assert(keys[0]@ == "CODEX_HOME"@); // checks provider_environment with check_provider_environment in boundary::values::provider_values_pin_admission_keys_in_order
    assert(keys[1]@ == "CMA_MODEL_PROXY_PLACEHOLDER"@);
}

pub fn check_provider_skills() {
    let ids = AgentProvider::reserved_skill_array();
    assert(ids[0]@ == "nyxid"@); // checks provider_skills with check_provider_skills in boundary::values::provider_values_pin_admission_keys_in_order
    assert(ids[1]@ == "ornn-agent-manual-cli"@);
}

}
