use cma_conversation_domain::capacity_settlement::{
    capacity_settlement, settles_full_log, smaller_settlement, CapacitySettlement, FullLogTurn,
};
use cma_conversation_domain::checkpoint_log::{
    accept_checkpoint_row, answers_checkpoint_turn, awaits_owner_input, checkpoint_fence, checkpoint_owner_step,
    matches_checkpoint_agent, valid_checkpoint_state, valid_log_positions, valid_queued_rows, CheckpointFenceRefusal,
    CheckpointHead, CheckpointOwnerStep, CheckpointRowRefusal, CheckpointState,
};
use cma_conversation_domain::mutation_admission::{
    admit_under_parent, admits_new_input, interrupt_outlived_turn, valid_mutation_proofs, AdmittingParent, InputMarks,
    MutationProofs, ParentRefusal,
};

verus! {

pub fn check_checkpoint_row() {
    let open = accept_checkpoint_row(true, None, 4);
    let expected = accept_checkpoint_row(true, Some(4), 4);
    let undated = accept_checkpoint_row(false, Some(3), 4);
    let other = accept_checkpoint_row(true, Some(3), 4);
    assert(open is Ok && expected is Ok && undated == Err::<(), _>(CheckpointRowRefusal::Undated) && other == Err::<(), _>(CheckpointRowRefusal::FenceWithoutMessage)); // checks checkpoint_row_rule with check_checkpoint_row in checkpoint_log::a_fence_waits_for_the_next_dated_row
}

pub fn check_checkpoint_owner() {
    let queued = checkpoint_owner_step(false, false, false, true, true);
    let twice = checkpoint_owner_step(false, false, true, false, false);
    let first = checkpoint_owner_step(true, false, false, false, false);
    let steered = checkpoint_owner_step(true, true, false, true, true);
    let second = checkpoint_owner_step(true, false, false, true, false);
    let late = checkpoint_owner_step(true, false, false, false, true);
    assert(queued is Queue && twice is DuplicateQueued && first is Open && steered is Steer && second is Unexpected && late is Unexpected); // checks checkpoint_owner_rule with check_checkpoint_owner in checkpoint_log::owner_messages_queue_open_or_steer
}

pub fn check_checkpoint_answer() {
    let answered = answers_checkpoint_turn(true, true, false);
    let idle = answers_checkpoint_turn(false, true, false);
    let ownerless = answers_checkpoint_turn(true, false, false);
    let fenced = answers_checkpoint_turn(true, true, true);
    assert(answered && !idle && !ownerless && !fenced); // checks checkpoint_answer_rule with check_checkpoint_answer in checkpoint_log::an_agent_message_answers_owner_input
}

pub fn check_checkpoint_fence() {
    let next = checkpoint_fence(4, 4, true);
    let other = checkpoint_fence(3, 4, true);
    let ownerless = checkpoint_fence(4, 4, false);
    let last = checkpoint_fence(u64::MAX, u64::MAX, true);
    assert(next == Ok::<u64, CheckpointFenceRefusal>(5) && other == Err::<u64, _>(CheckpointFenceRefusal::Misplaced) && ownerless == other && last == Err::<u64, _>(CheckpointFenceRefusal::NoNextRow)); // checks checkpoint_fence_rule with check_checkpoint_fence in checkpoint_log::a_fence_waits_for_the_next_dated_row
}

pub fn check_log_positions() {
    let inside = valid_log_positions(4, &[None, Some(1), Some(4)]);
    let zero_row = [Some(0u64)];
    let zero = valid_log_positions(4, &zero_row);
    let ahead_row = [Some(5u64)];
    let ahead = valid_log_positions(4, &ahead_row);
    assert(zero_row@[0] == Some(0u64) && ahead_row@[0] == Some(5u64) && inside && !zero && !ahead); // checks log_positions_rule with check_log_positions in checkpoint_log::held_positions_name_rows_of_the_log
}

pub fn check_checkpoint_state() {
    let empty = CheckpointState {
        created: true, latest_turn: None, active: None, outcome: None, message: None, message_role: false,
        message_text: false, owner: false, answers: 0, lost_frames: 0, metadata: false, fenced: false,
        fence_dated: None, answer_turn: None, answer: None,
    };
    let running = CheckpointState {
        latest_turn: Some(4), active: Some(4), outcome: Some(TurnOutcome::Active), message: Some(6), message_role: true,
        owner: true, answers: 1, fenced: true, fence_dated: Some(true), ..empty
    };
    let done = CheckpointState {
        latest_turn: Some(4), outcome: Some(TurnOutcome::Completed), answer_turn: Some(4), answer: Some(6), ..empty
    };
    let new = valid_checkpoint_state(empty);
    let open = valid_checkpoint_state(running);
    let answered = valid_checkpoint_state(done);
    let uncreated = valid_checkpoint_state(CheckpointState { created: false, ..empty });
    let older = valid_checkpoint_state(CheckpointState { latest_turn: Some(5), ..running });
    let undated = valid_checkpoint_state(CheckpointState { fence_dated: Some(false), ..running });
    let ownerless = valid_checkpoint_state(CheckpointState { owner: false, ..running });
    let remains = valid_checkpoint_state(CheckpointState { metadata: true, ..done });
    let failed = valid_checkpoint_state(CheckpointState { outcome: Some(TurnOutcome::Failed), ..done });
    let early = valid_checkpoint_state(CheckpointState { answer: Some(4), ..done });
    assert(new && open && answered && !uncreated && !older && !undated && !ownerless && !remains && !failed && !early); // checks checkpoint_state_rule with check_checkpoint_state in checkpoint_log::only_an_open_turn_leaves_its_facts
}

pub fn check_queued_rows() {
    let rows = [1u64, 4];
    let twice = [4u64, 1, 4];
    let zero = [0u64];
    let distinct = valid_queued_rows(4, &rows);
    let short = valid_queued_rows(3, &rows);
    let repeated = valid_queued_rows(4, &twice);
    let unplaced = valid_queued_rows(4, &zero);
    assert(rows@[1] == 4 && twice@[0] == twice@[2] && zero@[0] == 0 && distinct && !short && !repeated && !unplaced); // checks queued_rows_rule with check_queued_rows in checkpoint_log::queued_messages_have_distinct_rows
}

pub fn check_checkpoint_agent() {
    let held = CheckpointHead { through: 6, active: Some(4), generation: Some(2) };
    let same = matches_checkpoint_agent(held, held, true, None);
    let waiting = matches_checkpoint_agent(held, held, true, Some(7));
    let passed = matches_checkpoint_agent(held, held, true, Some(6));
    let renamed = matches_checkpoint_agent(held, held, false, None);
    let later = matches_checkpoint_agent(held, CheckpointHead { through: 7, ..held }, true, None);
    let idle = matches_checkpoint_agent(held, CheckpointHead { active: None, ..held }, true, None);
    let restarted = matches_checkpoint_agent(held, CheckpointHead { generation: Some(3), ..held }, true, None);
    assert(same && waiting && !passed && !renamed && !later && !idle && !restarted); // checks checkpoint_agent_rule with check_checkpoint_agent in checkpoint_log::a_checkpoint_describes_one_state_of_its_agent
}

pub fn check_unfinished_input() {
    let ownerless = awaits_owner_input(true, false, false);
    let fenced = awaits_owner_input(true, true, true);
    let complete = awaits_owner_input(true, true, false);
    let idle = awaits_owner_input(false, false, false);
    assert(ownerless && fenced && !complete && !idle); // checks unfinished_input_rule with check_unfinished_input in checkpoint_log::unfinished_logs_wait_for_owner_input
}

pub fn check_mutation_proofs() {
    let none = MutationProofs { settings: false, execution: false, trigger: false, claim: true, guard: false };
    let command = MutationProofs { execution: true, guard: true, ..none };
    let settings = MutationProofs { settings: true, claim: false, guard: true, ..none };
    let plain = valid_mutation_proofs(none, false);
    let sent = valid_mutation_proofs(command, true);
    let changed = valid_mutation_proofs(settings, true);
    let idle = valid_mutation_proofs(command, false);
    let both = valid_mutation_proofs(MutationProofs { trigger: true, ..command }, true);
    let claimed = valid_mutation_proofs(MutationProofs { claim: true, ..settings }, true);
    let unclaimed = valid_mutation_proofs(MutationProofs { claim: false, ..command }, true);
    let unguarded = valid_mutation_proofs(MutationProofs { guard: false, ..settings }, true);
    assert(plain && sent && changed && !idle && !both && !claimed && !unclaimed && !unguarded); // checks mutation_proofs_rule with check_mutation_proofs in mutation_admission::a_change_carries_one_matching_proof
}

pub fn check_input_admission() {
    let held = InputMarks { operation: Some(4), attempt: Some((1, 0)) };
    let same = admits_new_input(false, false, held, held);
    let settled = admits_new_input(false, false, held, InputMarks { operation: None, attempt: None });
    let logged = admits_new_input(true, false, held, held);
    let queued = admits_new_input(false, true, held, held);
    let operation = admits_new_input(false, false, held, InputMarks { operation: Some(6), ..held });
    let retried = admits_new_input(false, false, held, InputMarks { attempt: Some((2, 0)), ..held });
    let recovered = admits_new_input(false, false, held, InputMarks { attempt: Some((1, 1)), ..held });
    assert(!same && !settled && logged && queued && operation && retried && recovered); // checks input_admission_rule with check_input_admission in mutation_admission::only_new_input_needs_admission
}

pub fn check_ended_interrupt() {
    let ended = interrupt_outlived_turn(true, true, false, None, Some(3), 3);
    let confirmed = interrupt_outlived_turn(false, true, false, None, Some(3), 3);
    let busy = interrupt_outlived_turn(true, false, false, None, Some(3), 3);
    let stopping = interrupt_outlived_turn(true, true, true, None, Some(3), 3);
    let running = interrupt_outlived_turn(true, true, false, Some(4), Some(3), 3);
    let restarted = interrupt_outlived_turn(true, true, false, None, Some(4), 3);
    let unopened = interrupt_outlived_turn(true, true, false, None, None, 3);
    assert(ended && !confirmed && !busy && !stopping && !running && !restarted && !unopened); // checks ended_interrupt_rule with check_ended_interrupt in mutation_admission::an_interrupt_retires_after_its_turn
}

pub fn check_parent_admission() {
    let active = AdmittingParent { same_parent: true, capturing: false, unchanged: true, active: true, transitional: false };
    let paused = AdmittingParent { active: false, transitional: true, ..active };
    let sent = admit_under_parent(true, false, true, active);
    let recovered = admit_under_parent(false, true, false, active);
    let kept = admit_under_parent(true, false, false, paused);
    let empty = admit_under_parent(false, false, true, active);
    let foreign = admit_under_parent(true, false, true, AdmittingParent { same_parent: false, capturing: true, ..active });
    let captured = admit_under_parent(true, false, true, AdmittingParent { capturing: true, unchanged: false, ..active });
    let claimed = admit_under_parent(true, false, true, paused);
    let changed = admit_under_parent(true, false, true, AdmittingParent { unchanged: false, ..active });
    let conflict = Err::<(), ParentRefusal>(ParentRefusal::Conflict);
    assert(sent is Ok && recovered is Ok && kept is Ok && empty == conflict && foreign == conflict && claimed == conflict && changed == conflict && captured == Err::<(), _>(ParentRefusal::CheckpointInProgress)); // checks parent_admission_rule with check_parent_admission in mutation_admission::the_parent_admits_input_in_a_working_phase
}

pub fn check_full_log_turn() {
    let turn = FullLogTurn {
        running: true, failed: false, stopping: false, cleaning: false, settled: true, output_current: true,
    };
    let refused = settles_full_log(turn, 1);
    let nothing = settles_full_log(turn, 0);
    let idle = settles_full_log(FullLogTurn { running: false, ..turn }, 1);
    let failed = settles_full_log(FullLogTurn { failed: true, ..turn }, 1);
    let stopping = settles_full_log(FullLogTurn { stopping: true, ..turn }, 1);
    let cleaning = settles_full_log(FullLogTurn { cleaning: true, ..turn }, 1);
    let working = settles_full_log(FullLogTurn { settled: false, ..turn }, 1);
    let older = settles_full_log(FullLogTurn { output_current: false, ..turn }, 1);
    assert(refused && !nothing && !idle && !failed && !stopping && !cleaning && !working && !older); // checks full_log_turn_rule with check_full_log_turn in capacity_settlement::only_a_running_turn_ends_because_of_a_full_log
}

pub fn check_capacity_settlement() {
    let whole = capacity_settlement(CapacitySettlement::Native, 64, 64, true, 1);
    let large = capacity_settlement(CapacitySettlement::Native, 65, 64, true, 1);
    let open = capacity_settlement(CapacitySettlement::Native, 64, 64, false, 1);
    let twice = capacity_settlement(CapacitySettlement::Native, 64, 64, true, 2);
    let failed = capacity_settlement(CapacitySettlement::Failure, 1, 64, true, 1);
    let private = capacity_settlement(CapacitySettlement::Private, 1, 64, true, 1);
    assert(whole is Native && large is Failure && open is Failure && twice is Failure && failed is Failure && private is Private); // checks capacity_settlement_rule with check_capacity_settlement in capacity_settlement::a_whole_original_end_is_kept
}

pub fn check_smaller_settlement() {
    let failure = smaller_settlement(CapacitySettlement::Native, false);
    let private = smaller_settlement(CapacitySettlement::Failure, true);
    let empty = smaller_settlement(CapacitySettlement::Failure, false);
    let last = smaller_settlement(CapacitySettlement::Private, true);
    assert(failure == Some(CapacitySettlement::Failure) && private == Some(CapacitySettlement::Private) && empty is None && last is None); // checks smaller_settlement_rule with check_smaller_settlement in capacity_settlement::a_refused_end_becomes_smaller_until_nothing_remains
}

}
