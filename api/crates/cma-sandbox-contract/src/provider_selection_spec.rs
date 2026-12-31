verus! {

pub open spec fn provider_connection_service_rule(service: ModelConnectionServices) -> bool {
    &&& service.managed == "chrono-llm-public"
    &&& service.legacy_managed == "chrono-llm"
    &&& service.subscription == "cma:codex-subscription"
}

pub open spec fn provider_environment_rule(names: Seq<&str>) -> bool {
    names == seq!["CODEX_HOME", "CMA_MODEL_PROXY_PLACEHOLDER"]
}

pub open spec fn provider_skill_ids_rule(names: [&str; 2]) -> bool {
    names[0] == "nyxid" && names[1] == "ornn-agent-manual-cli"
}

}
