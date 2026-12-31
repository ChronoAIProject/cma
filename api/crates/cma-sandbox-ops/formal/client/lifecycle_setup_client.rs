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

pub fn check_admitted_first_message_source_rule(initial: &str, captured: &str) {
    let explicit = admitted_first_message_source(Some(initial), Some(captured), SetupBehavior::PublicRepository);
    assert(match explicit { FirstMessage::Recorded(value) => value == initial, _ => false }); // checks admitted_first_message_source_rule with lifecycle_setup_client::check_admitted_first_message_source_rule in lifecycle_setup::admitted_setup_preserves_source_bytes_and_lazy_fallback
    let saved = admitted_first_message_source(None, Some(captured), SetupBehavior::RepositoryChoice);
    assert(match saved { FirstMessage::Recorded(value) => value == captured, _ => false });
    let missing = admitted_first_message_source(None, None, SetupBehavior::PublicRepository);
    assert(missing is None);
    let old = admitted_first_message_source(None, None, SetupBehavior::ManagedRepository);
    assert(old is LegacyBuilder);
    let legacy = admitted_first_message_source(None, Some(captured), SetupBehavior::Legacy);
    assert(legacy is None);
}

pub fn check_admitted_first_message_purpose_rule() {
    let explicit = admitted_first_message_purpose(Some("owner task"));
    assert(explicit is Task); // checks admitted_first_message_purpose_rule with lifecycle_setup_client::check_admitted_first_message_purpose_rule in lifecycle_setup::admitted_setup_preserves_source_bytes_and_lazy_fallback
    let implicit = admitted_first_message_purpose(None);
    assert(implicit is Setup);
}
}
