use cma_conversation_service::ownership::{
    exact_owner, local_owner, recording_target, OwnerStamp,
};

verus! {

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
}
