verus! {

pub open spec fn inside_log(through: u64, position: Option<u64>) -> bool {
    position matches Some(sequence) ==> 1 <= sequence <= through
}

pub open spec fn checkpoint_row_rule(
    dated: bool, expected: Option<u64>, sequence: u64, accepted: Result<(), CheckpointRowRefusal>,
) -> bool {
    let follows = expected matches Some(next) ==> next == sequence;
    match accepted {
        Ok(_) => dated && follows,
        Err(CheckpointRowRefusal::Undated) => !dated,
        Err(CheckpointRowRefusal::FenceWithoutMessage) => dated && !follows,
    }
}

pub open spec fn checkpoint_owner_rule(
    active: bool, steering: bool, queued: bool, owner: bool, answered: bool, step: CheckpointOwnerStep,
) -> bool {
    let first = !owner && !answered;
    match step {
        CheckpointOwnerStep::Queue => !active && !queued,
        CheckpointOwnerStep::DuplicateQueued => !active && queued,
        CheckpointOwnerStep::Steer => active && steering,
        CheckpointOwnerStep::Open => active && !steering && first,
        CheckpointOwnerStep::Unexpected => active && !steering && !first,
    }
}

pub open spec fn checkpoint_answer_rule(active: bool, owner: bool, fenced: bool, answers: bool) -> bool {
    answers <==> !fenced && owner && active
}

pub open spec fn checkpoint_fence_rule(
    operation: u64, sequence: u64, owner: bool, expected: Result<u64, CheckpointFenceRefusal>,
) -> bool {
    let placed = owner && operation == sequence;
    match expected {
        Ok(next) => placed && next == sequence + 1,
        Err(CheckpointFenceRefusal::Misplaced) => !placed,
        Err(CheckpointFenceRefusal::NoNextRow) => placed && sequence == u64::MAX,
    }
}

pub open spec fn log_positions_rule(through: u64, positions: Seq<Option<u64>>, valid: bool) -> bool {
    valid <==> forall |i: int| 0 <= i < positions.len() ==> inside_log(through, #[trigger] positions[i])
}

pub open spec fn checkpoint_state_rule(state: CheckpointState, valid: bool) -> bool {
    let paired = (state.message is Some <==> state.message_role)
        && (state.fence_dated is Some <==> state.fenced)
        && (state.answer is Some <==> state.answer_turn is Some)
        && (state.active is Some <==> state.outcome == Some(TurnOutcome::Active));
    let open = state.latest_turn == state.active && state.answer is None;
    let cleared = state.message is None && !state.message_text && !state.owner && !state.metadata
        && !state.fenced && state.lost_frames == 0;
    let answered = state.answer matches Some(answer) ==>
        0 < state.answer_turn->Some_0 < answer <= i64::MAX && state.latest_turn == state.answer_turn
            && state.outcome == Some(TurnOutcome::Completed);
    valid <==> state.created && paired && state.fence_dated != Some(false)
        && (state.answers > 0 ==> state.owner)
        && (state.active is Some ==> open)
        && (state.active is None ==> cleared && answered)
}

pub open spec fn queued_rows_rule(through: u64, rows: Seq<u64>, valid: bool) -> bool {
    valid <==> (forall |i: int| 0 <= i < rows.len() ==> 1 <= #[trigger] rows[i] <= through)
        && (forall |i: int, j: int| 0 <= i < j < rows.len() ==> #[trigger] rows[i] != #[trigger] rows[j])
}

pub open spec fn checkpoint_agent_rule(
    held: CheckpointHead, agent: CheckpointHead, same_conversation: bool, expected: Option<u64>, matched: bool,
) -> bool {
    matched <==> held == agent && same_conversation && (expected matches Some(next) ==> held.through < next)
}

pub open spec fn unfinished_input_rule(active: bool, owner: bool, fenced: bool, unfinished: bool) -> bool {
    !unfinished <==> !fenced && (active ==> owner)
}

}
