use cma_operation_runner::agent_ownership::member_write_diagnostics::{
    member_command_deadline, member_command_outcome, unfinished_member_command,
};

verus! {

pub fn check_member_command_outcome(error: Option<Option<i32>>) {
    let conflict = member_command_outcome(Some(Some(112)));
    let success = member_command_outcome(None);
    assert(conflict@ == "write_conflict"@ && success@ == "ok"@); // checks member_command_outcome_result with check_member_command_outcome in member_write_diagnostics::member_command_outcomes_keep_driver_code_and_drop_state_distinct
    let uncoded = member_command_outcome(Some(None));
    assert(uncoded@ == "driver_error"@);
    let actual = member_command_outcome(error);
    assert(error is Some && error != Some(Some(112)) ==> actual@ == "driver_error"@);
}

pub fn check_member_command_deadline(mut finished: bool) {
    let outcome = member_command_deadline(&mut finished);
    assert(finished && outcome@ == "deadline"@); // checks member_command_deadline_result with check_member_command_deadline in member_write_diagnostics::member_command_outcomes_keep_driver_code_and_drop_state_distinct
}

pub fn check_unfinished_member_command(finished: bool) {
    let unfinished = unfinished_member_command(false);
    let already_finished = unfinished_member_command(true);
    assert(unfinished && !already_finished); // checks unfinished_member_command_result with check_unfinished_member_command in member_write_diagnostics::member_command_outcomes_keep_driver_code_and_drop_state_distinct
    let actual = unfinished_member_command(finished);
    assert(actual <==> !finished);
}

}
