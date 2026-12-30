use cma_sandbox_contract::provider_selection::AgentProvider;

verus! {

pub fn check_provider_connections(provider: AgentProvider) {
    let routes = provider.connection_services();
    assert(routes.managed@ == "chrono-llm-public"@);
    assert(routes.legacy_managed@ == "chrono-llm"@);
    assert(routes.subscription@ == "cma:codex-subscription"@);
}

pub fn check_provider_environment(provider: AgentProvider) {
    let keys = provider.reserved_environment_names();
    assert(keys.len() == 2);
    assert(keys[0]@ == "CODEX_HOME"@);
    assert(keys[1]@ == "CMA_MODEL_PROXY_PLACEHOLDER"@);
}

pub fn check_provider_skills() {
    let ids = AgentProvider::reserved_skill_array();
    assert(ids[0]@ == "nyxid"@);
    assert(ids[1]@ == "ornn-agent-manual-cli"@);
}

}
