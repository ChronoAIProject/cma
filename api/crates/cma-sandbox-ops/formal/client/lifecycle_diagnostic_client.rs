use cma_sandbox_ops::lifecycle_diagnostic_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_lifecycle_diagnostic_fresh_rule() {
    let exact = lifecycle_diagnostic_fresh(true, true, 3, 3, true, 7, 7_000);
    assert(exact);
    let early = lifecycle_diagnostic_fresh(true, true, 3, 3, true, 7, 6_999);
    assert(!early);
    let foreign = lifecycle_diagnostic_fresh(true, false, 3, 3, true, 7, 7_999);
    assert(!foreign); // checks lifecycle_diagnostic_fresh_rule with lifecycle_diagnostic_client::check_lifecycle_diagnostic_fresh_rule in lifecycle_diagnostic::lifecycle_diagnostic_fresh_rule
}
pub fn check_lifecycle_preparation_category_rule(same_failure: bool, class: &str) {
    let category = lifecycle_preparation_category(same_failure, class);
    assert(category.is_some() ==> same_failure);
    let known = lifecycle_preparation_category(true, "agent_runtime_contract_mismatch");
    assert(known.is_some() && known.unwrap()@ == "agent_runtime_contract_mismatch"@);
    let stale = lifecycle_preparation_category(false, "agent_runtime_rejected");
    assert(stale.is_none());
    let sanitized = lifecycle_preparation_category(true, "provider_secret_detail");
    assert(sanitized.is_some() && sanitized.unwrap()@ == "agent_preparation_failed"@); // checks lifecycle_preparation_category_rule with lifecycle_diagnostic_client::check_lifecycle_preparation_category_rule in lifecycle_diagnostic::lifecycle_preparation_category_rule
}
pub fn check_lifecycle_startup_diagnostic_rule(initial_transition: bool, class: &str) {
    let diagnostic = lifecycle_startup_diagnostic(initial_transition, class);
    assert(diagnostic.is_some() ==> initial_transition);
    let deadline = lifecycle_startup_diagnostic(true, "agent_startup_deadline");
    assert(deadline.is_some() && deadline.unwrap()@ == "agent_startup_deadline: The admitted Agent startup deadline elapsed."@);
    let other = lifecycle_startup_diagnostic(true, "agent_runtime_rejected");
    assert(other.is_none());
    let late = lifecycle_startup_diagnostic(false, "agent_startup_refused");
    assert(late.is_none()); // checks lifecycle_startup_diagnostic_rule with lifecycle_diagnostic_client::check_lifecycle_startup_diagnostic_rule in lifecycle_diagnostic::lifecycle_startup_diagnostic_rule
}
}
