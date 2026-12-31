use cma_conversation_domain::{forgotten_resource, next_log_sequence, observe_log_sequence};

verus! {

pub fn check_next_log_sequence(cursor: u64, floor: u64) {
    let next = next_log_sequence(cursor, floor);
    let from_floor = next_log_sequence(3, 8);
    let from_cursor = next_log_sequence(8, 3);
    let last_step = next_log_sequence(u64::MAX - 1, 0);
    let capped = next_log_sequence(0, u64::MAX);
    let ghost highest = if cursor >= floor { cursor as int } else { floor as int };
    let ghost expected = if highest == u64::MAX as int { highest } else { highest + 1 };
    assert(next as int == expected && from_floor == 9 && from_cursor == 9 && last_step == u64::MAX && capped == u64::MAX); // checks next_log_sequence_rule with check_next_log_sequence in sequence::next_log_sequence_advances_the_highest_value_until_saturation
}

pub fn check_observe_log_sequence(cursor: u64, tail: u64) {
    let observed = observe_log_sequence(cursor, tail);
    let follows_tail = observe_log_sequence(3, 8);
    let keeps_cursor = observe_log_sequence(8, 3);
    let equal = observe_log_sequence(8, 8);
    assert(observed == (if cursor >= tail { cursor } else { tail }) && follows_tail == 8 && keeps_cursor == 8 && equal == 8); // checks observe_log_sequence_rule with check_observe_log_sequence in sequence::log_sequence_observation_preserves_the_highest_value
}

pub fn check_forgotten_resource(resource_id: &str) {
    let key = forgotten_resource(resource_id);
    let first = forgotten_resource("a");
    let second = forgotten_resource("b");
    assert(key@ == resource_id@ && first@ == "a"@ && second@ == "b"@); // checks forgotten_resource_rule with check_forgotten_resource in sequence::forget_preserves_other_resource_reservations
}

} // verus!
