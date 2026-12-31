use cma_conversation_domain::agent_environment::{
    environment_digest_input, history_feature, unsupported_feature, RuntimeIncarnationFields,
};

verus! {

pub fn check_history_feature(reason: &'static str) {
    let allowed = history_feature(true, reason);
    let denied = history_feature(false, reason);
    assert(allowed.visibility is Available && allowed.reason@ == reason@ && !allowed.writable && denied.visibility is Forbidden && denied.reason@ == "view_history_required"@ && denied.scope@ == "agent_turn_history"@ && !denied.writable); // checks history_feature_rule with check_history_feature in agent_environment::environment_features_preserve_scope_and_refusals
}

pub fn check_unsupported_feature() {
    let feature = unsupported_feature();
    assert(feature.visibility is Unsupported && !feature.writable && feature.reason@ == "not_supported_by_contract"@ && feature.scope@ == "none"@); // checks unsupported_feature_rule with check_unsupported_feature in agent_environment::environment_features_preserve_scope_and_refusals
}

pub fn check_environment_digest_input(agent: &str, boot: &str) {
    let known = environment_digest_input(agent, Some(RuntimeIncarnationFields { boot: Some(boot), generation: Some(0x0102_0304_0506_0708) }));
    let no_boot = environment_digest_input(agent, Some(RuntimeIncarnationFields { boot: None, generation: Some(1) }));
    let no_generation = environment_digest_input(agent, Some(RuntimeIncarnationFields { boot: Some(boot), generation: None }));
    let no_runtime = environment_digest_input(agent, None);
    let ghost framed = known matches Some(input) && input.agent@ == agent.spec_bytes() && input.boot@ == boot.spec_bytes()
        && input.separator@[0] == 0 && input.generation@[0] == 1 && input.generation@[1] == 2 && input.generation@[7] == 8;
    assert(framed && no_boot is None && no_generation is None && no_runtime is None); // checks environment_digest_input_rule with check_environment_digest_input in agent_environment::environment_identity_requires_both_runtime_coordinates
}

}
