use cma_core_store::agent_log_reads::rules::*;
use vstd::prelude::*;

verus! {

pub fn a_request_names_one_ordered_page() {
    let page = permits_window(Window::Page { after: 9, limit: 200 }, 200);
    let empty = permits_window(Window::Page { after: 9, limit: 0 }, 200);
    let large = permits_window(Window::Page { after: 9, limit: 201 }, 200);
    let range = permits_window(Window::Range { after: 2, through: 2, limit: 1 }, 200);
    let backwards = permits_window(Window::Range { after: 2, through: 1, limit: 1 }, 200);
    let prefix = permits_window(Window::Prefix { through: 900 }, 200);
    assert(page && !empty && !large && range && !backwards && prefix); // checks log_window_request_rule with agent_log_window_client::a_request_names_one_ordered_page in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn a_window_stays_inside_the_captured_log() {
    let cut = window_bounds(Window::Page { after: 99, limit: 200 }, 100);
    let beyond = window_bounds(Window::Page { after: 500, limit: 200 }, 100);
    let range = window_bounds(Window::Range { after: 99, through: 900, limit: 1 }, 100);
    let empty = window_bounds(Window::Range { after: 900, through: 900, limit: 1 }, 100);
    let refused = window_bounds(Window::Range { after: 99, through: 101, limit: 2 }, 100);
    let prefix = window_bounds(Window::Prefix { through: 101 }, 100);
    assert(cut == Some((99u64, 100u64)) && beyond == Some((100u64, 100u64)) && range == Some((99u64, 100u64)) && empty == Some((900u64, 900u64)) && refused is None && prefix is None); // checks log_window_bounds_rule with agent_log_window_client::a_window_stays_inside_the_captured_log in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn a_scan_keeps_only_the_requested_rows() {
    let first = keeps_row(Window::Page { after: 4, limit: 2 }, 5, 0);
    let before = keeps_row(Window::Page { after: 4, limit: 2 }, 4, 0);
    let full = keeps_row(Window::Page { after: 4, limit: 2 }, 7, 2);
    let inside = keeps_row(Window::Range { after: 4, through: 6, limit: 9 }, 6, 1);
    let after = keeps_row(Window::Range { after: 4, through: 6, limit: 9 }, 7, 1);
    let prefix = keeps_row(Window::Prefix { through: 3 }, 3, 2);
    let tail = keeps_row(Window::Prefix { through: 3 }, 4, 2);
    assert(first && !before && !full && inside && !after && prefix && !tail); // checks log_window_row_rule with agent_log_window_client::a_scan_keeps_only_the_requested_rows in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn a_window_misses_no_row() {
    let complete = window_complete(3, 4, 7);
    let short = window_complete(2, 4, 7);
    let long = window_complete(4, 4, 7);
    let backwards = window_complete(0, 7, 4);
    assert(complete && !short && !long && !backwards); // checks log_window_complete_rule with agent_log_window_client::a_window_misses_no_row in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn a_segmented_head_comes_before_the_legacy_proof(head: u64) {
    let segmented = window_source(Some(&head), false);
    let proved = window_source(None::<&u64>, true);
    let unproved = window_source(None::<&u64>, false);
    assert(segmented == WindowSource::Segmented(&head) && proved is Proved && unproved is Unproved); // checks log_window_source_rule with agent_log_window_client::a_segmented_head_comes_before_the_legacy_proof in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn a_large_answer_is_refused_before_its_read() {
    let read = compatibility_rows(10, 266, 256);
    let exceeded = compatibility_rows(10, 267, 256);
    let backwards = compatibility_rows(10, 9, 256);
    let wide = compatibility_rows(0, 70000, 80000);
    assert(read == CompatibilityRows::Read(256) && exceeded is Exceeded && backwards is Invalid && wide is Invalid); // checks log_window_capacity_rule with agent_log_window_client::a_large_answer_is_refused_before_its_read in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn rows_follow_each_other_in_one_agent(agent: &str, other: &str)
    requires agent@ != other@,
{
    let next = next_row(agent, agent, 7, 4, 2);
    let foreign = next_row(agent, other, 7, 4, 2);
    let gap = next_row(agent, agent, 8, 4, 2);
    let repeated = next_row(agent, agent, 6, 4, 2);
    assert(next && !foreign && !gap && !repeated); // checks log_window_next_row_rule with agent_log_window_client::rows_follow_each_other_in_one_agent in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn a_byte_budget_is_never_exceeded() {
    let exact = charge_row(60, 40, 100);
    let over = charge_row(60, 41, 100);
    let free = charge_row(60, 41, usize::MAX);
    assert(exact == Some(100usize) && over is None && free == Some(60usize)); // checks log_window_bytes_rule with agent_log_window_client::a_byte_budget_is_never_exceeded in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn an_answer_page_is_complete() {
    let page = answer_range_end(10, 5, 200, 15);
    let short = answer_range_end(10, 6, 200, 15);
    let empty = answer_range_end(10, 0, 200, 15);
    let large = answer_range_end(10, 201, 200, 900);
    let last = answer_range_end(u64::MAX, 1, 200, u64::MAX);
    assert(page == Some(15u64) && short is None && empty is None && large is None && last is None); // checks log_answer_range_rule with agent_log_window_client::an_answer_page_is_complete in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn a_command_binds_its_own_prefix(agent: &str, other: &str)
    requires agent@ != other@,
{
    let bound = command_in_prefix(agent, agent, 5, 5);
    let foreign = command_in_prefix(agent, other, 5, 5);
    let later = command_in_prefix(agent, agent, 6, 5);
    assert(bound && !foreign && !later); // checks log_bound_command_rule with agent_log_window_client::a_command_binds_its_own_prefix in agent_log_window::a_window_keeps_its_bounds_and_order
}

pub fn a_prefix_keeps_its_lineage(value: &str, other: &str)
    requires value@ != other@,
{
    let same = continues_prefix(
        PrefixAgent { id: value, owner: value, sandbox: value, workspace: value, worktree: value, creation_worktree: value, created_at: value, through: 9 },
        PrefixAgent { id: value, owner: value, sandbox: value, workspace: value, worktree: value, creation_worktree: value, created_at: value, through: 7 });
    let owner = continues_prefix(
        PrefixAgent { id: value, owner: other, sandbox: value, workspace: value, worktree: value, creation_worktree: value, created_at: value, through: 9 },
        PrefixAgent { id: value, owner: value, sandbox: value, workspace: value, worktree: value, creation_worktree: value, created_at: value, through: 7 });
    let origin = continues_prefix(
        PrefixAgent { id: value, owner: value, sandbox: value, workspace: value, worktree: value, creation_worktree: other, created_at: value, through: 9 },
        PrefixAgent { id: value, owner: value, sandbox: value, workspace: value, worktree: value, creation_worktree: value, created_at: value, through: 7 });
    let shorter = continues_prefix(
        PrefixAgent { id: value, owner: value, sandbox: value, workspace: value, worktree: value, creation_worktree: value, created_at: value, through: 6 },
        PrefixAgent { id: value, owner: value, sandbox: value, workspace: value, worktree: value, creation_worktree: value, created_at: value, through: 7 });
    assert(same && !owner && !origin && !shorter); // checks log_prefix_lineage_rule with agent_log_window_client::a_prefix_keeps_its_lineage in agent_log_window::a_window_keeps_its_bounds_and_order
}

}
