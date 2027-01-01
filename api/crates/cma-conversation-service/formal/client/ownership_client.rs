use cma_conversation_service::ownership::{
    attachment_owner_plan, borrow_owner_stamp, exact_owner, local_owner, recording_owner,
    recording_target, OwnerStamp,
};

verus! {

pub fn check_borrow_owner_stamp(agent: &String, instance: &String, epoch: u64, protocol: u32) {
    let original_agent = "agent A".to_owned();
    let original_instance = "instance B".to_owned();
    let stamp = borrow_owner_stamp(&original_agent, &original_instance, 17, 3);
    assert(stamp.0@ == "agent A"@); // checks borrow_owner_stamp_rule with check_borrow_owner_stamp in ownership_projection_keeps_all_original_fields
    assert(stamp.1@ == "instance B"@ && stamp.2 == 17 && stamp.3 == 3);
    let actual = borrow_owner_stamp(agent, instance, epoch, protocol);
    assert(actual.0@ == agent@ && actual.1@ == instance@ && actual.2 == epoch && actual.3 == protocol);
}

pub fn check_exact_owner(expected: OwnerStamp, observed: Option<OwnerStamp>) {
    let actual = exact_owner(expected, observed);
    let live = exact_owner(("a", "p", 8, 1), Some(("a", "p", 8, 1)));
    let protocol = exact_owner(("a", "p", 8, 1), Some(("a", "p", 8, 2)));
    let absent = exact_owner(("a", "p", 8, 1), None);
    assert(live && !protocol && !absent && (actual <==> observed is Some && observed->Some_0.0@ == expected.0@ && observed->Some_0.1@ == expected.1@ && observed->Some_0.2 == expected.2 && observed->Some_0.3 == expected.3)); // checks exact_owner_rule with check_exact_owner in ownership_boundaries
}

pub fn check_local_owner(agent: &str, instance: &str, captured: OwnerStamp) {
    let actual = local_owner(agent, instance, captured);
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let same = local_owner("a", "one", ("a", "one", 1, 1));
    let foreign = local_owner("a", "one", ("a", "two", 1, 1));
    assert(same && !foreign && (actual <==> agent@ == captured.0@ && instance@ == captured.1@)); // checks local_owner_rule with check_local_owner in ownership_boundaries
}

pub fn check_recording_target(conversation: &str, generation: u64, entry: Option<(&str, u64, bool, bool)>) {
    let actual = recording_target(conversation, generation, entry);
    let current = recording_target("t", 1, Some(("t", 1, true, false)));
    let stale = recording_target("t", 1, Some(("t", 2, true, false)));
    let ended = recording_target("t", 1, Some(("t", 1, true, true)));
    assert(current && !stale && !ended && (actual <==> entry is Some && entry->Some_0.0@ == conversation@ && entry->Some_0.1 == generation && entry->Some_0.2 && !entry->Some_0.3)); // checks recording_target_rule with check_recording_target in ownership_boundaries
}

pub fn check_recording_owner(expected: OwnerStamp, captured: Option<OwnerStamp>, current: bool) {
    let token = ("a", "p", 8, 1);
    let stale = recording_owner(token, Some(token), false);
    assert(!stale); // checks recording_owner_rule with check_recording_owner in ownership_boundaries
    let live = recording_owner(token, Some(token), true);
    assert(live);
    let missing = recording_owner(token, None, true);
    assert(!missing);
    let observed = recording_owner(expected, captured, current);
    assert(observed ==> current && captured is Some && captured->Some_0.2 == expected.2);
}

pub fn check_attachment_owner() {
    let token = Some(("a", "p", 8, 1));
    let idle = attachment_owner_plan("a", Some("p"), token, true, false);
    assert(idle is Refuse); // checks attachment_owner_plan_rule with check_attachment_owner in ownership_boundaries
    let stale = attachment_owner_plan("a", Some("p"), token, false, true);
    assert(stale is Refuse);
    let available = attachment_owner_plan("a", Some("p"), token, true, true);
    assert(available is Owned);
    let local = attachment_owner_plan("a", None, None, false, false);
    assert(local is Local);
}
}
