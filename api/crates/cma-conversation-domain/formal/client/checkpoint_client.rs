use cma_conversation_domain::{checkpoint_turn_completion, checkpoint_turn_result};

verus! {

pub fn check_checkpoint_turn_completion(
    sequence: u64,
    active_turn: Option<u64>,
    owner_seen: bool,
    completed: bool,
    gap_frames: u64,
    latest_message: (bool, bool, Option<u64>),
) {
    let ghost expected = match (active_turn, owner_seen, completed, gap_frames, latest_message) {
        (Some(active), true, true, 0, (true, true, message_sequence)) if active == sequence => {
            let answer_sequence = if message_sequence is Some { message_sequence->Some_0 } else { 0u64 };
            Some((false, Some((active, answer_sequence))))
        },
        (Some(active), true, true, gaps, _) if active == sequence && gaps >= 1 =>
            Some((true, None)),
        (Some(active), true, _, _, _) if active == sequence => Some((false, None)),
        _ => None,
    };
    let actual = checkpoint_turn_completion(
        sequence, active_turn, owner_seen, completed, gap_frames, latest_message,
    );
    assert(actual == expected); // checks checkpoint_turn_result with check_checkpoint_turn_completion in checkpoint_turn::terminal_turn_decision_uses_exact_checkpoint_evidence
}

proof fn checkpoint_turn_boundaries() {
    let reply = (true, true, Some(13u64));
    assert(checkpoint_turn_result(8, Some(8), true, true, 0, reply, Some((false, Some((8, 13))))));
    assert(checkpoint_turn_result(8, Some(8), true, true, 1, reply, Some((true, None))));
    assert(!checkpoint_turn_result(8, Some(8), true, true, 1, reply, Some((false, Some((8, 13))))));
    assert(checkpoint_turn_result(8, Some(7), true, true, 0, reply, None));
    assert(checkpoint_turn_result(8, Some(9), true, true, 0, reply, None));
    assert(checkpoint_turn_result(8, Some(8), false, true, 0, reply, None));
    assert(!checkpoint_turn_result(8, Some(8), false, true, 0, reply, Some((false, None))));
    assert(checkpoint_turn_result(8, None, true, true, 0, reply, None));
    assert(checkpoint_turn_result(8, Some(8), true, false, 1, reply, Some((false, None))));
    assert(checkpoint_turn_result(8, Some(8), true, true, 0, (true, true, None), Some((false, Some((8, 0))))));
    assert(checkpoint_turn_result(8, Some(8), true, true, 0, (false, true, Some(13)), Some((false, None))));
    assert(checkpoint_turn_result(8, Some(8), true, true, 0, (true, false, Some(13)), Some((false, None))));
}

}
