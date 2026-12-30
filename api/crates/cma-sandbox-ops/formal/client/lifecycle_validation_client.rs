use cma_sandbox_ops::lifecycle_validation_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_lifecycle_name_rule() {
    let valid = lifecycle_name(true, 80, 64, false);
    assert(valid);
    let too_many_characters = lifecycle_name(true, 80, 65, false);
    assert(!too_many_characters); // checks lifecycle_name_rule with lifecycle_validation_client::check_lifecycle_name_rule in lifecycle_validation::lifecycle_name_rule
}
pub fn check_lifecycle_message_rule(nonblank: bool, bytes: usize, bound: usize) {
    let accepted = lifecycle_message(nonblank, bytes, bound);
    assert(accepted ==> nonblank);
    let edge = lifecycle_message(true, 262_144, 262_144);
    assert(edge);
    let too_long = lifecycle_message(true, 262_145, 262_144);
    assert(!too_long); // checks lifecycle_message_rule with lifecycle_validation_client::check_lifecycle_message_rule in lifecycle_validation::lifecycle_message_rule
}
pub fn check_lifecycle_context_rule() {
    let ordinary = lifecycle_context(false, true, true, false);
    assert(ordinary is Allowed);
    let conflict = lifecycle_context(true, true, true, true);
    assert(conflict is RepositoryNeedsNew); // checks lifecycle_context_rule with lifecycle_validation_client::check_lifecycle_context_rule in lifecycle_validation::lifecycle_context_rule
}
pub fn check_lifecycle_identifier_rule() {
    let id = &[b'a'];
    let valid = lifecycle_identifier(id, 1);
    assert(valid); // checks lifecycle_identifier_rule with lifecycle_validation_client::check_lifecycle_identifier_rule in lifecycle_validation::lifecycle_identifier_rule
    let foreign = &[b'/'];
    let rejected = lifecycle_identifier(foreign, 1);
    assert(!rejected);
}
pub fn check_lifecycle_repository_url_rule() {
    let clean = RepositoryUrlFacts {
        https: true, github: true, no_username: true, no_password: true, no_port: true,
        no_query: true, no_fragment: true, segments: 2, strict_task: true, valid_task_segments: true,
    };
    let accepted = lifecycle_repository_url(clean);
    assert(accepted);
    let different = lifecycle_repository_url(RepositoryUrlFacts { no_password: false, ..clean });
    assert(!different); // checks lifecycle_repository_url_rule with lifecycle_validation_client::check_lifecycle_repository_url_rule in lifecycle_validation::lifecycle_repository_url_rule
}
pub fn check_lifecycle_repository_ref_rule() {
    let legacy = lifecycle_repository_ref(255, false, false, false);
    assert(legacy);
    let unsafe_task = lifecycle_repository_ref(128, false, true, false);
    assert(!unsafe_task); // checks lifecycle_repository_ref_rule with lifecycle_validation_client::check_lifecycle_repository_ref_rule in lifecycle_validation::lifecycle_repository_ref_rule
}
pub fn check_lifecycle_service_limit_rule() {
    let limit = lifecycle_service_limit(64);
    assert(limit);
    let past_limit = lifecycle_service_limit(65);
    assert(!past_limit); // checks lifecycle_service_limit_rule with lifecycle_validation_client::check_lifecycle_service_limit_rule in lifecycle_validation::lifecycle_service_limit_rule
}
pub fn check_lifecycle_service_append_rule() {
    let legacy_duplicate = lifecycle_service_append(true, true);
    assert(legacy_duplicate);
    let current_duplicate = lifecycle_service_append(false, true);
    assert(!current_duplicate); // checks lifecycle_service_append_rule with lifecycle_validation_client::check_lifecycle_service_append_rule in lifecycle_validation::lifecycle_service_append_rule
}
pub fn check_recorded_lifecycle_agent_rule(
    sandbox: &str, workspace: &str, origin: Option<&str>, parent: &str, target: &str, operation: &str,
) {
    let accepted = recorded_lifecycle_agent(sandbox, workspace, origin, parent, target, operation);
    assert(accepted ==> sandbox@ == parent@ && workspace@ == target@ && origin.is_some()
        && origin.unwrap()@ == operation@);
    let exact = recorded_lifecycle_agent("s", "w", Some("op"), "s", "w", "op");
    assert(exact);
    let foreign = recorded_lifecycle_agent("s", "w", Some("old"), "s", "w", "op");
    assert(!foreign); // checks recorded_lifecycle_agent_rule with lifecycle_validation_client::check_recorded_lifecycle_agent_rule in lifecycle_validation::recorded_lifecycle_agent_rule
}
}
