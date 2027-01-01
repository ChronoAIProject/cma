use cma_conversation_service::observation_refresh_rules::*;
use std::cmp::Ordering;
use vstd::{prelude::*, std_specs::iter::IteratorSpec};

verus! {

pub fn refresh_uses_the_exact_token_and_strict_window() {
    let original = ("agent", "created", "host", 7);
    let wrong_agent = observation_refresh(original, ("other", "created", "host", 7), Ordering::Less, Some(true));
    let wrong_creation = observation_refresh(original, ("agent", "different", "host", 7), Ordering::Less, Some(true));
    let wrong_host = observation_refresh(original, ("agent", "created", "other", 7), Ordering::Less, Some(true));
    let wrong_epoch = observation_refresh(original, ("agent", "created", "host", 8), Ordering::Less, Some(true));
    let equal = observation_refresh(original, original, Ordering::Equal, None);
    let late = observation_refresh(original, original, Ordering::Greater, None);
    let renew = observation_refresh(original, original, Ordering::Less, None);
    let revoked = observation_refresh(original, original, Ordering::Less, Some(false));
    let inspect = observation_refresh(original, original, Ordering::Less, Some(true));
    assert(wrong_agent is Revoke && wrong_creation is Revoke && wrong_host is Revoke && wrong_epoch is Revoke && equal is Revoke && late is Revoke && renew is Renew && revoked is Revoke && inspect is InspectSnapshot); // checks observation_refresh_rule with observation_refresh_rules_client::refresh_uses_the_exact_token_and_strict_window in observation_refresh_rules::refresh_uses_the_exact_token_and_strict_window
}


pub fn retained_observation_lane_keeps_the_exact_identity_and_live_result() {
    let token = ("agent-a", "start-1", "owner-a", 9u64);
    let inspect = observation_retained_lane(token, token, None);
    let current = observation_retained_lane(token, token, Some(true));
    let stale = observation_retained_lane(token, token, Some(false));
    let agent = observation_retained_lane(token, ("agent-b", "start-1", "owner-a", 9u64), Some(true));
    let created = observation_retained_lane(token, ("agent-a", "start-2", "owner-a", 9u64), None);
    let owner = observation_retained_lane(token, ("agent-a", "start-1", "owner-b", 9u64), Some(true));
    let epoch = observation_retained_lane(token, ("agent-a", "start-1", "owner-a", 10u64), None);
    assert(inspect is InspectCurrent && current is Current && stale is Refused && agent is Refused && created is Refused && owner is Refused && epoch is Refused); // checks observation_retained_lane_rule with observation_refresh_rules_client::retained_observation_lane_keeps_the_exact_identity_and_live_result in observation_refresh_rules::retained_observation_lane_keeps_the_exact_identity_and_live_result
}

pub fn observation_refresh_uses_the_whole_lane_and_reads_the_reached_hint() {
    let states = [false, true];
    let terminal = [false, false];
    let active = |value: &bool| -> (out: bool) ensures out == *value, { *value };
    let pending = || -> (out: bool) ensures out, { true };
    let off = || -> (out: bool) ensures !out, { false };
    let states_iter = states.iter();
    let terminal_iter = terminal.iter();
    assert(states_iter.remaining().len() == 2 && terminal_iter.remaining().len() == 2);
    assert(*states_iter.remaining()[1]);
    assert(!*terminal_iter.remaining()[0] && !*terminal_iter.remaining()[1]);
    assert(active.ensures((states_iter.remaining()[1],), true));
    assert forall |i: int| 0 <= i < terminal_iter.remaining().len()
        implies !active.ensures((terminal_iter.remaining()[i],), true) by {
        assert(i == 0 || i == 1);
    }
    let regular = observation_refresh_lane(states.iter(), active, false, off);
    let hint_present = observation_refresh_lane(states.iter(), active, true, pending);
    let hint_missing = observation_refresh_lane(states.iter(), active, true, off);
    let nobody_live = observation_refresh_lane(terminal.iter(), active, true, pending);
    assert(regular && hint_present && !hint_missing && !nobody_live); // checks observation_refresh_lane_rule with observation_refresh_rules_client::observation_refresh_uses_the_whole_lane_and_reads_the_reached_hint in observation_refresh_rules::observation_refresh_uses_the_whole_lane_and_reads_the_reached_hint
}

pub proof fn one_refresh_subscriber_answer<'a, T: 'a, F: Fn(&'a T) -> bool>(
    subscribers: Seq<&'a T>, active: F, index: int, a: bool, b: bool,
)
    requires
        refresh_subscriber_answers(subscribers, active),
        0 <= index < subscribers.len(),
        active.ensures((subscribers[index],), a),
        active.ensures((subscribers[index],), b),
    ensures a == b,
{
    if a != b {
        assert(active.ensures((subscribers[index],), true));
        assert(active.ensures((subscribers[index],), false));
    }
}

pub proof fn one_refresh_hint_answer<H: FnOnce() -> bool>(hinted: H, a: bool, b: bool)
    requires refresh_hint_answer(hinted), hinted.ensures((), a), hinted.ensures((), b),
    ensures a == b,
{
}


pub fn refresh_snapshot_forwards_only_the_exact_reached_store_result() {
    let none = None::<Result<u64, u8>>;
    let valid = Some(Ok::<u64, u8>(41));
    let failed = Some(Err::<u64, u8>(16));
    let skip = observation_refresh_snapshot(&none, None);
    let success = observation_refresh_snapshot(&valid, None);
    let inspect = observation_refresh_snapshot(&failed, None);
    let revoke = observation_refresh_snapshot(&failed, Some(true));
    let error = observation_refresh_snapshot(&failed, Some(false));
    assert(skip is Skip && (success matches ObservationRefreshSnapshot::Deliver(receipt) && *receipt == Ok(41)) && (inspect matches ObservationRefreshSnapshot::InspectError(code) && *code == 16) && revoke is Revoke && (error matches ObservationRefreshSnapshot::Deliver(receipt) && *receipt == Err(16))); // checks observation_refresh_snapshot_rule with observation_refresh_rules_client::refresh_snapshot_forwards_only_the_exact_reached_store_result in observation_refresh_rules::refresh_snapshot_forwards_only_the_exact_reached_store_result
}

pub fn refresh_publication_preserves_terminal_notice_and_binds_the_new_result() {
    let ended = observation_refresh_publication(true, Some(&Ok::<u64, u8>(62)));
    let live_ended = observation_refresh_publication::<u64, u8>(false, None);
    let continued = observation_refresh_publication(false, Some(&Ok::<u64, u8>(99)));
    let failed = observation_refresh_publication(false, Some(&Err::<u64, u8>(32)));
    assert(ended is Keep && live_ended is End && (continued matches ObservationRefreshPublication::Publish(false, notice) && *notice == Ok(99)) && (failed matches ObservationRefreshPublication::Publish(true, notice) && *notice == Err(32))); // checks observation_refresh_publication_rule with observation_refresh_rules_client::refresh_publication_preserves_terminal_notice_and_binds_the_new_result in observation_refresh_rules::refresh_publication_preserves_terminal_notice_and_binds_the_new_result
}


pub fn refresh_cycle_keeps_timer_and_hint_effects_distinct() {
    let timer = observation_refresh_cycle(ObservationRefreshWake::Timer);
    let hint = observation_refresh_cycle(ObservationRefreshWake::Hint);
    assert(!timer.hinted_only && timer.reset_interval && hint.hinted_only && !hint.reset_interval); // checks observation_refresh_cycle_rule with observation_refresh_rules_client::refresh_cycle_keeps_timer_and_hint_effects_distinct in observation_refresh_rules::refresh_cycle_keeps_timer_and_hint_effects_distinct
}

pub fn refresh_membership_never_publishes_to_a_later_subscriber() {
    let late = observation_refresh_membership::<u8>(None);
    let refused = observation_refresh_membership(Some(Err(22u8)));
    let original = observation_refresh_membership(Some(Ok::<_, u8>(())));
    assert(late is Skip && (refused matches ObservationRefreshMembership::Refuse(error) && error == 22) && original is Inspect); // checks observation_refresh_membership_rule with observation_refresh_rules_client::refresh_membership_never_publishes_to_a_later_subscriber in observation_refresh_rules::refresh_membership_never_publishes_to_a_later_subscriber
}


pub fn observation_refresh_member_keeps_the_exact_live_id_and_authorization() {
    let live = 65u32;
    let stale = 31u32;
    let kept = observation_refresh_member(false, 82, &live);
    let excluded = observation_refresh_member(true, 91, &stale);
    assert((kept matches Some((id, authorization)) && id == 82 && *authorization == 65) && excluded == None); // checks observation_refresh_member_rule with observation_refresh_rules_client::observation_refresh_member_keeps_the_exact_live_id_and_authorization in observation_refresh_rules::observation_refresh_member_keeps_the_exact_live_id_and_authorization
}


pub fn refresh_collect_preserves_every_selected_lane_in_order() {
    let lanes = [81u64, 7u64, 31u64];
    let input = lanes.as_slice().iter();
    let owed = |lane: &u64| -> (answer: Option<u64>)
        ensures answer == if *lane == 7 { None } else { Some(*lane) }
    {
        if *lane == 7 { None } else { Some(*lane) }
    };
    proof {
        assert(input.remaining() =~= seq![&lanes[0], &lanes[1], &lanes[2]]);
        assert forall |i: int| 0 <= i < input.remaining().len() implies
            owed.ensures((input.remaining()[i],), observation_selected_lane(input.remaining()[i], owed))
        by {
            let lane = input.remaining()[i];
            assert(owed.ensures((lane,), if *lane == 7 { None } else { Some(*lane) }));
        };
        assert forall |i: int, answer: Option<u64>| 0 <= i < input.remaining().len()
            && #[trigger] owed.ensures((input.remaining()[i],), answer) implies
            answer == observation_selected_lane(input.remaining()[i], owed)
        by {
            let lane = input.remaining()[i];
            assert(owed.ensures((lane,), observation_selected_lane(lane, owed)));
        };
        assert(observation_refresh_collect_answers(input.remaining(), owed));
        assert(observation_selected_lane(&lanes[0], owed) == Some(81));
        assert(observation_selected_lane(&lanes[1], owed) == None);
        assert(observation_selected_lane(&lanes[2], owed) == Some(31));
        let original = input.remaining();
        assert(observation_refresh_prefix(original, owed, 0) =~= seq![]);
        assert(observation_refresh_prefix(original, owed, 1) =~= seq![81u64]);
        assert(observation_refresh_prefix(original, owed, 2) =~= seq![81u64]);
        assert(observation_refresh_prefix(original, owed, 3) =~= seq![81u64, 31u64]);
    }
    let selected = observation_refresh_collect(input, owed);
    assert(selected@ =~= seq![81u64, 31u64]); // checks observation_refresh_collect_rule with observation_refresh_rules_client::refresh_collect_preserves_every_selected_lane_in_order in observation_refresh_rules::refresh_collect_preserves_every_selected_lane_in_order
}


pub proof fn one_refresh_collect_answer<'a, Lane: 'a, Authority, F: Fn(&'a Lane) -> Option<Authority>>(
    lanes: Seq<&'a Lane>, select: F, index: int, a: Option<Authority>, b: Option<Authority>,
)
    requires
        observation_refresh_collect_answers(lanes, select),
        0 <= index < lanes.len(),
        select.ensures((lanes[index],), a),
        select.ensures((lanes[index],), b),
    ensures a == b,
{
    assert(a == observation_selected_lane(lanes[index], select));
    assert(b == observation_selected_lane(lanes[index], select));
}

}
