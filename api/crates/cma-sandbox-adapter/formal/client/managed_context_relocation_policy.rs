use cma_sandbox_adapter::managed_context_relocation_policy::*;
use vstd::prelude::*;

verus! {

pub fn observe_instruction_path(observed: &str, expected: &str) {
    let result = instruction_path(observed, expected);
    let yes = instruction_path("home/AGENTS.md", "home/AGENTS.md");
    let drift = instruction_path("other", "home/AGENTS.md");
    let edge = instruction_path("", "home/AGENTS.md");
    assert((result ==> observed@ == expected@)
        && (yes && !drift && !edge)); // checks instruction_path_rule with managed_context_relocation_policy::observe_instruction_path in managed_context_relocation::instruction_path_edges
}

pub fn observe_file_read_bound(size: u64, encoded: usize) {
    let result = file_read_bound(size, encoded);
    let yes = file_read_bound(32768, 43692);
    let drift = file_read_bound(32769, 43692);
    let edge = file_read_bound(32768, 43693);
    assert((result ==> size <= 32768 && encoded <= 43692)
        && (yes && !drift && !edge)); // checks file_read_bound_rule with managed_context_relocation_policy::observe_file_read_bound in managed_context_relocation::file_read_bound_edges
}

pub fn observe_same_instructions(actual: &[u8], expected: &[u8]) {
    let result = same_instructions(actual, expected);
    let yes = same_instructions(&[1, 2], &[1, 2]);
    let drift = same_instructions(&[1, 2], &[2, 1]);
    let edge = same_instructions(&[1, 2], &[1]);
    assert((result ==> actual@.len() == expected@.len() && actual@ =~= expected@)
        && (yes && !drift && !edge)); // checks same_instructions_rule with managed_context_relocation_policy::observe_same_instructions in managed_context_relocation::same_instructions_edges
}

pub fn observe_goal_input_capacity(home: usize, session: usize) {
    let result = goal_input_capacity(home, session);
    let yes = goal_input_capacity(10, 36);
    let drift = goal_input_capacity(usize::MAX, 0);
    let edge = goal_input_capacity(0, usize::MAX);
    assert((match result { Some((full, bytes)) => full as int == home as int + 6 && bytes as int >= full as int + session as int + 24, None => (home as int + session as int + 6) * 6 + 24 > usize::MAX })
        && (yes == Some((16, 336)) && drift.is_none() && edge.is_none())); // checks goal_input_capacity_rule with managed_context_relocation_policy::observe_goal_input_capacity in managed_context_relocation::goal_input_capacity_edges
}

pub fn observe_instruction_capacity(bytes: usize) {
    let result = instruction_capacity(bytes);
    let yes = instruction_capacity(0);
    let drift = instruction_capacity(usize::MAX);
    let edge = instruction_capacity(usize::MAX - 10);
    assert((match result { Some(total) => total as int > bytes as int && total as int - bytes as int == 10, None => bytes > usize::MAX - 10 })
        && (yes == Some(10) && drift.is_none() && edge == Some(usize::MAX))); // checks instruction_capacity_rule with managed_context_relocation_policy::observe_instruction_capacity in managed_context_relocation::instruction_capacity_edges
}

}
