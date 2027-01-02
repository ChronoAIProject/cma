use cma_core_store::agent_observation_lease::{acquisition::rules::*, custody_rules::*};
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::ownership::{Member, Membership};
use vstd::prelude::*;

verus! {

fn each_repetition_waits_twice_as_long() {
    let first = acquisition_delay(0);
    let second = acquisition_delay(1);
    let third = acquisition_delay(2);
    let fourth = acquisition_delay(3);
    let last = acquisition_delay(4);
    assert(first == None::<u64> && second == Some(10u64) && third == Some(20u64) && fourth == Some(40u64) && last == Some(80u64)); // checks observer_delay_rule with observation_acquisition_client::each_repetition_waits_twice_as_long in observation_acquisition::the_waits_double_from_ten_milliseconds
}

fn no_repetition_starts_after_the_end() {
    let timed_out = acquisition_late(true, false);
    let past = acquisition_late(false, true);
    let early = acquisition_late(false, false);
    assert(timed_out && past && !early); // checks observer_late_rule with observation_acquisition_client::no_repetition_starts_after_the_end in observation_acquisition::an_aborted_attempt_is_repeated_until_the_end
}

fn a_winner_must_live_and_be_served(membership: &Membership)
    requires membership.now_ms == 1000, membership.members@.len() == 1,
        membership.members@[0].instance_id@ == "a"@, membership.members@[0].expires_at_ms == 9000, !membership.members@[0].draining,
{
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    assert(observation_member(&membership.members@[0], "a", 1000));
    let lease = LeaseFacts { created_at: "a", instance_id: "a", expires: 1001 };
    let usable = winner_usable(&lease, "a", membership);
    let ended = winner_usable(&LeaseFacts { expires: 1000, ..lease }, "a", membership);
    let unserved = winner_usable(&LeaseFacts { instance_id: "bb", ..lease }, "a", membership);
    let other = winner_usable(&LeaseFacts { instance_id: "bb", ..lease }, "bb", membership);
    assert((usable matches Ok(usable) && usable) && (ended matches Ok(usable) && !usable) && (unserved matches Ok(usable) && !usable) && (other matches Err(refused) && refused is Incarnation)); // checks observer_winner_rule with observation_acquisition_client::a_winner_must_live_and_be_served in observation_acquisition::a_usable_winner_ends_the_repetition
}

fn only_a_takeover_asks_members_for_admission() {
    let takeover = members_to_admit(Some(1u8), 2u8);
    let ordinary = members_to_admit(None::<u8>, 2u8);
    assert(takeover == Some((1u8, 2u8)) && ordinary == None::<(u8, u8)>); // checks observer_members_rule with observation_acquisition_client::only_a_takeover_asks_members_for_admission in observation_acquisition::a_takeover_fences_both_members
}

fn only_a_confirmed_abort_is_repeated() {
    let aborted = acquisition_repeats(AcquisitionFailure::Aborted);
    let read = acquisition_repeats(AcquisitionFailure::Read);
    let member = acquisition_repeats(AcquisitionFailure::MemberUnavailable);
    let driver = acquisition_repeats(AcquisitionFailure::Driver);
    assert(aborted && !read && !member && !driver); // checks observer_repeat_rule with observation_acquisition_client::only_a_confirmed_abort_is_repeated in observation_acquisition::every_failure_of_an_attempt_has_its_name
}

fn an_unknown_commit_gives_no_custody() {
    let committed = acquired(CommitResolution::<u8>::Committed, 7u8);
    let aborted = acquired(CommitResolution::Retry(1u8), 7u8);
    let unknown = acquired(CommitResolution::Unknown(2u8), 7u8);
    let failed = acquired(CommitResolution::Failed(3u8), 7u8);
    assert(committed == Ok::<Option<u8>, u8>(Some(7u8)) && aborted == Ok::<Option<u8>, u8>(None) && unknown == Err::<Option<u8>, u8>(2u8) && failed == Err::<Option<u8>, u8>(3u8)); // checks observer_commit_rule with observation_acquisition_client::an_unknown_commit_gives_no_custody in observation_acquisition::an_unknown_commit_gives_no_custody
}

fn a_named_lease_is_never_created_again() {
    let stored = custody_start(true, false);
    let named = custody_start(true, true);
    let first = custody_start(false, false);
    let missing = custody_start(false, true);
    assert(stored is Use && named is Use && first is Create && missing is Disappeared); // checks observer_start_rule with observation_acquisition_client::a_named_lease_is_never_created_again in observation_acquisition::a_named_lease_is_never_created_again
}

fn a_claim_needs_its_incarnation_and_a_free_epoch() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let same = claim_fits("a", "a", 9223372036854775806);
    let other = claim_fits("bb", "a", 1);
    let full = claim_fits("a", "a", 9223372036854775807);
    assert(same && !other && !full); // checks observer_claim_rule with observation_acquisition_client::a_claim_needs_its_incarnation_and_a_free_epoch in observation_acquisition::a_foreign_or_full_lease_is_refused
}

fn only_the_named_live_lease_asks_its_holder() {
    let named = custody_use(true, true);
    let live = custody_use(true, false);
    let ended = custody_use(false, true);
    assert(named is AskHolder && live is Keep && ended is Acquire); // checks observer_use_rule with observation_acquisition_client::only_the_named_live_lease_asks_its_holder in observation_acquisition::a_live_lease_is_kept
}

fn a_serving_holder_keeps_its_lease() {
    let serves = holder_step(Some(true));
    let ended = holder_step(Some(false));
    let absent = holder_step(None);
    assert(serves is Keep && ended is Fence && absent is Absent); // checks observer_holder_rule with observation_acquisition_client::a_serving_holder_keeps_its_lease in observation_acquisition::a_takeover_asks_the_former_holder
}

fn an_unregistered_member_has_no_state() {
    let serves = member_in_state(Some(true), true);
    let ended = member_in_state(Some(false), false);
    let changed = member_in_state(Some(false), true);
    let absent = member_in_state(None, false);
    assert(serves && ended && !changed && !absent); // checks observer_state_rule with observation_acquisition_client::an_unregistered_member_has_no_state in observation_acquisition::a_member_that_does_not_serve_gets_no_custody
}

fn another_protocol_is_not_supported() {
    let same = protocol_supported(1, 1);
    let newer = protocol_supported(2, 1);
    let older = protocol_supported(0, 1);
    assert(same && !newer && !older); // checks observer_protocol_rule with observation_acquisition_client::another_protocol_is_not_supported in observation_acquisition::another_protocol_is_refused
}

fn a_draining_member_serves_no_reads() {
    let serves = observer_serves(true, false);
    let draining = observer_serves(true, true);
    let ended = observer_serves(false, false);
    assert(serves && !draining && !ended); // checks observer_serves_rule with observation_acquisition_client::a_draining_member_serves_no_reads in observation_acquisition::a_member_that_does_not_serve_gets_no_custody
}

fn each_side_of_a_takeover_has_its_fence() {
    let destination = member_fence(true);
    let source = member_fence(false);
    assert(destination.0 is Destination && destination.1@ == "observation_takeover_destination"@ && source.0 is Source && source.1@ == "observation_takeover_source"@); // checks observer_fence_rule with observation_acquisition_client::each_side_of_a_takeover_has_its_fence in observation_acquisition::a_takeover_fences_both_members
}

fn a_fence_writes_exactly_one_member() {
    let one = member_fenced(1);
    let none = member_fenced(0);
    let two = member_fenced(2);
    assert(one && !none && !two); // checks observer_fenced_rule with observation_acquisition_client::a_fence_writes_exactly_one_member in observation_acquisition::a_changed_member_is_not_fenced
}

fn only_a_takeover_writes_a_live_lease() {
    let takeover = cadence(true);
    let ordinary = cadence(false);
    assert(takeover is Refresh && ordinary is RefreshAfterEnd); // checks observer_cadence_rule with observation_acquisition_client::only_a_takeover_writes_a_live_lease in observation_acquisition::an_ended_lease_goes_to_the_new_member
}

}
