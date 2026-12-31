use cma_operation_runner::agent_ownership::member_view_rules::{
    member_observation_source, named_members_are_live, observed_name_is_valid, owner_row_counts,
    page_is_full,
};

verus! {

pub fn check_member_observation_source(source: Option<u64>) {
    let exact = member_observation_source(Some(17u64));
    assert(exact == Ok(17u64)); // checks member_observation_source_result with check_member_observation_source in member_view_rules::observation_uses_the_exact_configured_membership_source
    let absent = member_observation_source(None::<u64>);
    assert(absent is Err);
    let actual = member_observation_source(source);
    assert(actual is Ok <==> source is Some);
}

pub fn check_member_view() {
    let valid = observed_name_is_valid(128, 128, false);
    let empty = observed_name_is_valid(0, 128, false);
    let long = observed_name_is_valid(129, 128, false);
    let control = observed_name_is_valid(5, 128, true);
    assert(valid && !empty && !long && !control); // checks observed_name_result with check_member_view in member_view_rules::a_name_is_present_bounded_and_printable
    let open = page_is_full(15, 16);
    let full = page_is_full(16, 16);
    assert(full && !open); // checks full_page_result with check_member_view in member_view_rules::a_page_ends_at_its_limit
    let live = named_members_are_live(2, 2, 2);
    let missing = named_members_are_live(1, 1, 2);
    let unreadable = named_members_are_live(2, 1, 2);
    assert(live && !missing && !unreadable); // checks live_pair_result with check_member_view in member_view_rules::every_named_member_needs_one_readable_row
    let first = owner_row_counts(true, false);
    let foreign = owner_row_counts(false, false);
    let again = owner_row_counts(true, true);
    assert(first && !foreign && !again); // checks owner_row_result with check_member_view in member_view_rules::an_owner_row_counts_once_for_a_requested_sandbox
}

}
