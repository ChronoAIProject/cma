use cma_sandbox_ops::lifecycle_setup_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_setup_kind_rule(public_source: bool, repository: bool, machine: bool) {
    let plan = setup_kind(public_source, repository, machine);
    assert(plan.1 == machine);
    let local = setup_kind(false, false, false);
    assert(local.0 is EmptyWorkspace && !local.1);
    let public_plan = setup_kind(true, true, true);
    assert(public_plan.0 is PublicRepository && public_plan.1); // checks setup_kind_rule with lifecycle_setup_client::check_setup_kind_rule in lifecycle_setup::setup_kind_rule
}
pub fn check_first_message_source_rule(initial: bool, captured: bool, captured_only: bool, repository_profile: bool) {
    let plan = first_message_source(initial, captured, captured_only, repository_profile);
    assert(plan is LegacyBuilder ==> !initial && !captured && !captured_only && repository_profile);
    let explicit = first_message_source(true, true, true, true);
    assert(explicit is Initial);
    let old = first_message_source(false, false, false, true);
    assert(old is LegacyBuilder);
    let unprepared = first_message_source(false, false, true, true);
    assert(unprepared is None); // checks first_message_source_rule with lifecycle_setup_client::check_first_message_source_rule in lifecycle_setup::first_message_source_rule
}
}
