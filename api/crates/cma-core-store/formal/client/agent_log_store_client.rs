use cma_core_store::agent_log_store::rules::*;
use vstd::prelude::*;

verus! {

pub fn a_visit_ends_inside_the_captured_log() {
    let page = visit_span(4, 9, 3, false, Some(9));
    let before = visit_span(4, 9, 3, true, Some(9));
    let first = visit_span(0, 9, 200, true, Some(9));
    let beyond = visit_span(9, 10, 1, false, Some(9));
    let later = visit_span(12, 12, 1, false, Some(9));
    let backwards = visit_span(5, 4, 1, false, Some(9));
    let absent = visit_span(0, 0, 1, true, None);
    let missing = visit_span(0, 1, 1, false, None);
    assert(page == Some((4u64, 7u64)) && before == Some((3u64, 7u64)) && first == Some((0u64, 9u64)) && beyond is None && later is None && backwards is None && absent == Some((0u64, 0u64)) && missing is None); // checks log_visit_span_rule with agent_log_store_client::a_visit_ends_inside_the_captured_log in agent_log_store::a_visit_starts_and_ends_inside_the_captured_log
}

pub fn a_position_is_inside_the_captured_log() {
    let zero = position_in_log(0, 4);
    let first = position_in_log(1, 4);
    let last = position_in_log(4, 4);
    let later = position_in_log(5, 4);
    assert(!zero && first && last && !later); // checks requested_position_rule with agent_log_store_client::a_position_is_inside_the_captured_log in agent_log_store::a_point_is_read_only_inside_the_captured_log
}

pub fn a_command_owns_one_operation_and_one_turn(agent: &str, other: &str, found: u8)
    requires agent@ != other@,
{
    let operation = command_row(agent, agent, 3, (3, None::<&u8>), (4, None));
    let turn = command_row(agent, agent, 4, (3, Some(&found)), (4, None));
    let shared = command_row(agent, agent, 3, (3, Some(&found)), (3, None));
    let repeated = command_row(agent, agent, 3, (3, Some(&found)), (4, None));
    let twice = command_row(agent, agent, 4, (3, None), (4, Some(&found)));
    let foreign = command_row(agent, other, 3, (3, None::<&u8>), (4, None));
    assert(operation is Operation && turn is Turn && shared is Turn && repeated is Other && twice is Other && foreign is Other); // checks log_command_row_rule with agent_log_store_client::a_command_owns_one_operation_and_one_turn in agent_log_store::a_command_reads_only_its_operation_and_its_turn
}

}
