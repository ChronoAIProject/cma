use cma_sandbox_contract::provider_selection::{AgentProvider, reserved_skill_values};
use vstd::prelude::*;

verus! {

pub fn check_connection_routes() {
    let routes = AgentProvider::Codex.connection_services();
    let ghost exact = routes.managed == "chrono-llm-public"
        && routes.legacy_managed == "chrono-llm"
        && routes.subscription == "cma:codex-subscription";
    assert(exact); // checks provider_connection_service_rule with provider_selection_client::check_connection_routes in provider_connection_routes::provider_retains_the_three_original_connection_routes
}

pub fn check_environment() {
    let environment = AgentProvider::Codex.reserved_environment_names();
    assert(environment@ == seq!["CODEX_HOME", "CMA_MODEL_PROXY_PLACEHOLDER"]); // checks provider_environment_rule with provider_selection_client::check_environment in provider_connection_routes::provider_retains_the_ordered_environment_names
}

pub fn check_skill_ids() {
    let skills = reserved_skill_values();
    assert(skills[0] == "nyxid" && skills[1] == "ornn-agent-manual-cli"); // checks provider_skill_ids_rule with provider_selection_client::check_skill_ids in provider_connection_routes::provider_retains_the_ordered_skill_ids
}

}
