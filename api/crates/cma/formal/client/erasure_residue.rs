use cma::store::account_erasure::residue_rules::*;
use vstd::prelude::*;

verus! {

fn a_final_positive_owner_observation_still_counts() {
    let present = observed_any(&[false, false, true]);
    let absent = observed_any(&[false, false]);
    assert(present && !absent); // checks account_residue_any_rule with a_final_positive_owner_observation_still_counts in store::account_erasure::executor::residue::tests::any_remaining_authority_holds_completion
}

fn completion_needs_all_counts_and_a_readable_key_time() {
    let clear = every_census_count_is_clear(&[0, 0], 0, 0, 0, true);
    let records = every_census_count_is_clear(&[0, 8], 0, 0, 0, true);
    let objects = every_census_count_is_clear(&[0], 1, 0, 0, true);
    let homes = every_census_count_is_clear(&[0], 0, 1, 0, true);
    let keys = every_census_count_is_clear(&[0], 0, 0, 1, true);
    let time = every_census_count_is_clear(&[0], 0, 0, 0, false);
    assert(clear && !records && !objects && !homes && !keys && !time); // checks account_residue_census_rule with completion_needs_all_counts_and_a_readable_key_time in store::account_erasure::executor::residue::tests::any_remaining_authority_holds_completion
}

fn an_unknown_switch_cannot_authorize_absence() {
    let allowed = namespace_absence_allowed(Some(false), false);
    let present = namespace_absence_allowed(Some(false), true);
    let on = namespace_absence_allowed(Some(true), false);
    let unknown = namespace_absence_allowed(None, false);
    assert(allowed && !present && !on && !unknown); // checks account_namespace_absence_rule with an_unknown_switch_cannot_authorize_absence in store::account_erasure::optional::tests::only_disabled_and_observed_absent_can_skip
}

fn a_page_requires_confirmed_native_absence_and_durable_scope() {
    let needs_release = record_preflight(false, Some(0), false);
    let unread = record_preflight(true, None, false);
    let live = record_preflight(true, Some(1), true);
    let save = record_preflight(true, Some(0), true);
    let read = record_preflight(true, Some(0), false);
    assert(needs_release is Wait && unread is Wait && live is Wait && save is SaveScope && read is Read); // checks account_records_preflight_rule with a_page_requires_confirmed_native_absence_and_durable_scope in store::account_erasure::executor::records::tests::record_page_holds_before_save_and_reads_only_the_durable_scope
}

fn a_waiting_batch_does_not_continue_or_complete() {
    let hold = record_batch(true, true);
    let next = record_batch(false, true);
    let done = record_batch(false, false);
    assert(hold is Wait && next is Continue && done is Complete); // checks account_records_batch_rule with a_waiting_batch_does_not_continue_or_complete in store::account_erasure::executor::records::tests::record_page_holds_before_save_and_reads_only_the_durable_scope
}

}
