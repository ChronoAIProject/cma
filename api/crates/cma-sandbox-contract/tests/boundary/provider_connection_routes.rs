use cma_sandbox_contract::{
    codex::connections::{
        CODEX_SUBSCRIPTION_CONNECTION, CONNECTION_SERVICES, PUBLIC_CODEX_SERVICE,
    },
    provider_selection::AgentProvider,
};

#[test]
fn provider_retains_the_three_original_connection_routes() {
    let routes = AgentProvider::Codex.connection_services();
    assert_eq!(routes, CONNECTION_SERVICES);
    assert_eq!(routes.managed, "chrono-llm-public");
    assert_eq!(PUBLIC_CODEX_SERVICE, routes.managed);
    assert_eq!(routes.legacy_managed, "chrono-llm");
    assert_eq!(routes.subscription, "cma:codex-subscription");
    assert_eq!(CODEX_SUBSCRIPTION_CONNECTION, routes.subscription);
}

#[test]
fn provider_retains_the_ordered_environment_names() {
    assert_eq!(
        AgentProvider::Codex.reserved_environment_names(),
        &["CODEX_HOME", "CMA_MODEL_PROXY_PLACEHOLDER"],
    );
}

#[test]
fn provider_retains_the_ordered_skill_ids() {
    assert_eq!(
        AgentProvider::reserved_skill_ids().collect::<Vec<_>>(),
        ["nyxid", "ornn-agent-manual-cli"],
    );
}
