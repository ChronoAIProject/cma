use cma_connections::*;
use vstd::prelude::*;

verus! {
pub fn check_delivered_generation_rule() {
    let actual = delivered_generation(true, true, false, 4, 4, 4);
    assert(!actual); // checks delivered_generation_rule with check_delivered_generation_rule in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation
}

pub fn check_applying_binding_rule() {
    let actual = applying_binding(0, true);
    assert(!actual); // checks applying_binding_rule with check_applying_binding_rule in connections::targets::scope::github_binding::tests::binding_requires_delivery_for_the_current_scope_generation
}

pub fn check_escaped_width_rule() {
    let actual = escaped_width(31);
    assert(actual == 6); // checks escaped_width_rule with check_escaped_width_rule in connections::native_codex::ingress_request::tests::maximum_bound_includes_exact_version_escapes_and_final_lf
}

pub fn check_sum_rule() {
    let actual = checked_size(&[4usize]);
    proof { reveal_with_fuel(bytes_sum, 3); }
    assert(actual == Some(4)); // checks sum_rule with check_sum_rule in connections::native_codex::ingress_request::tests::maximum_bound_includes_exact_version_escapes_and_final_lf
}

pub fn check_problem_rule() {
    let actual = problem(ConnectionError::Invalid);
    assert(actual.0 == 422 && actual.1@ == "invalid_connection_request"@); // checks problem_rule with check_problem_rule in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_consent_rule() {
    let actual = consent(true, true, true, false);
    assert(actual is Forbidden); // checks consent_rule with check_consent_rule in consent_checks_exact_owner_and_catalog_capability_before_target_reads
}

pub fn check_service_selection_rule() {
    let actual = service_selection(true, true, false);
    assert(!actual); // checks service_selection_rule with check_service_selection_rule in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_handoff_url_rule() {
    let actual = handoff_url(false, false, false);
    assert(!actual); // checks handoff_url_rule with check_handoff_url_rule in start_refusals_keep_wire_problem_and_provider_order
}

pub fn check_requirement_path_rule() {
    let actual = use_requirements_first(true, true);
    assert(!actual); // checks requirement_path_rule with check_requirement_path_rule in ready_agent_and_active_handoff_have_distinct_provider_reads
}

pub fn check_active_mask_rule() {
    let actual = mask_active_requirement(true, true, true);
    assert(!actual); // checks active_mask_rule with check_active_mask_rule in ready_agent_and_active_handoff_have_distinct_provider_reads
}

pub fn check_intent_rule() {
    let actual = valid_intent(257, false);
    assert(!actual); // checks intent_rule with check_intent_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_observe_login_rule() {
    let actual = observe_login(true, true, true);
    assert(actual is Expired); // checks observe_login_rule with check_observe_login_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_owns_pending_rule() {
    let actual = owns_pending(false, true);
    assert(!actual); // checks owns_pending_rule with check_owns_pending_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_expired_write_rule() {
    let actual = refuses_expired_write(true, true);
    assert(!actual); // checks expired_write_rule with check_expired_write_rule in subscription_status_and_cancel_keep_terminal_and_foreign_intents
}

pub fn check_token_expiry_rule() {
    let actual = usable_token(Some(120_000_000_000));
    assert(!actual); // checks token_expiry_rule with check_token_expiry_rule in token_expiry_requires_strict_two_minute_margin
}

pub fn check_reusable_rule() {
    let actual = reusable_token(true, true, false);
    assert(!actual); // checks reusable_rule with check_reusable_rule in connections::subscriptions::tests::refresh_cases::forced_refresh_accepts_a_different_cache_published_while_waiting
}

pub fn check_refresh_authority_rule() {
    let actual = owns_refresh(false, true);
    assert(!actual); // checks refresh_authority_rule with check_refresh_authority_rule in connections::subscriptions::tests::refresh_cases::changed_incarnation_or_lease_holder_defeats_refresh_completion
}

}
