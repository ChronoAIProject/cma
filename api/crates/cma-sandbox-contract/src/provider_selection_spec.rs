verus! {

pub open spec fn provider_connections(provider: AgentProvider, result: ModelConnectionServices) -> bool {
    &&& provider is Codex
    &&& result.managed@ == "chrono-llm-public"@
    &&& result.legacy_managed@ == "chrono-llm"@
    &&& result.subscription@ == "cma:codex-subscription"@
}

pub open spec fn provider_environment(provider: AgentProvider, names: &[&str]) -> bool {
    &&& provider is Codex
    &&& names.len() == 2
    &&& names[0]@ == "CODEX_HOME"@
    &&& names[1]@ == "CMA_MODEL_PROXY_PLACEHOLDER"@
}

pub open spec fn provider_skills(ids: [&str; 2]) -> bool {
    &&& ids[0]@ == "nyxid"@
    &&& ids[1]@ == "ornn-agent-manual-cli"@
}

}
