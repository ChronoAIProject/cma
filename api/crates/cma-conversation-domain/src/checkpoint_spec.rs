verus! {

pub open spec fn checkpoint_turn_result(
    sequence: u64,
    active_turn: Option<u64>,
    owner_seen: bool,
    completed: bool,
    gap_frames: u64,
    latest_message: (bool, bool, Option<u64>),
    result: Option<(bool, Option<(u64, u64)>)>,
) -> bool {
    let answer = if completed && gap_frames == 0 && latest_message.0 && latest_message.1 {
        Some((sequence, match latest_message.2 {
            Some(value) => value,
            None => 0u64,
        }))
    } else {
        None
    };
    if active_turn == Some(sequence) && owner_seen {
        result == Some((completed && gap_frames > 0, answer))
    } else {
        result == None
    }
}

}
