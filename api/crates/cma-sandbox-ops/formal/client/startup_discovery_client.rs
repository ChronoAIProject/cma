use cma_sandbox_ops::agent_worker::startup_discovery_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_startup_discovery_lane_rule(index: usize) {
    let result = startup_discovery_lane(index);
    assert(result.1 == (index as int + 1) % 3);
    let skill = startup_discovery_lane(2);
    let wrapped = startup_discovery_lane(3);
    let ghost original_cycle = skill == (AgentDiscoveryLane::Skill, 0usize, false)
        && wrapped == (AgentDiscoveryLane::Control, 1usize, false);
    assert(original_cycle); // checks startup_discovery_lane_rule with startup_discovery_client::check_startup_discovery_lane_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
}

pub fn check_startup_discovery_scope_rule(saved: Option<(&str, u32, u64)>, current: (&str, u32, u64)) {
    let same = startup_discovery_scope(saved, current);
    assert(same && saved is Some ==> saved->Some_0.0@ == current.0@ && saved->Some_0.1 == current.1);
    let stale = startup_discovery_scope(Some(("member", 4, 8)), ("member", 4, 9));
    assert(!stale); // checks startup_discovery_scope_rule with startup_discovery_client::check_startup_discovery_scope_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let same = startup_discovery_scope(Some(("member", 4, 9)), ("member", 4, 9));
    assert(same);
}

pub fn check_startup_discovery_page_rule(placed: &[bool], limit: u16) {
    let admitted = startup_discovery_page(placed, limit);
    let ghost covers_full_page = forall|i: int| 0 <= i < placed@.len() ==> placed@[i];
    assert(admitted ==> placed@.len() <= limit && covers_full_page); // checks startup_discovery_page_rule with startup_discovery_client::check_startup_discovery_page_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let later_foreign = startup_discovery_page(&[true, false, true], 3);
    assert(!later_foreign);
    let exact_limit = startup_discovery_page(&[true, true], 2);
    assert(exact_limit);
}

pub fn check_startup_discovery_probe_rule(parents: &[&str], expected: &str) {
    let admitted = startup_discovery_probe(parents, expected);
    let ghost all = forall|i: int| 0 <= i < parents@.len() ==> (#[trigger] parents@[i])@ == expected@;
    assert(admitted ==> all); // checks startup_discovery_probe_rule with startup_discovery_client::check_startup_discovery_probe_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let foreign = startup_discovery_probe(&["expected", "foreign", "expected"], "expected");
    assert(!foreign);
    let exact = startup_discovery_probe(&["expected", "expected"], "expected");
    assert(exact);
}

pub fn check_startup_discovery_cursor_rule(revision: u64, observed: u64) {
    let same_revision = startup_discovery_cursor(revision, None, Some((observed, &[3u8], &[8u8])));
    assert(same_revision ==> revision == observed); // checks startup_discovery_cursor_rule with startup_discovery_client::check_startup_discovery_cursor_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let absent = startup_discovery_cursor(7, Some((&[1u8], &[9u8])), None);
    assert(absent);
}

pub fn check_startup_discovery_remaining_rule(limit: u16, probes: usize) {
    let remaining = startup_discovery_remaining(limit, probes);
    assert(remaining <= limit);
    let partial = startup_discovery_remaining(5, 2);
    assert(partial == 3); // checks startup_discovery_remaining_rule with startup_discovery_client::check_startup_discovery_remaining_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let exhausted = startup_discovery_remaining(2, 2);
    assert(exhausted == 0);
}

pub fn check_startup_discovery_limit_rule(limit: u16, maximum: u16) {
    let accepted = startup_discovery_limit(limit, maximum);
    assert(accepted ==> limit > 0 && limit <= maximum); // checks startup_discovery_limit_rule with startup_discovery_client::check_startup_discovery_limit_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let full = startup_discovery_limit(200, 200);
    assert(full);
    let zero = startup_discovery_limit(0, 200);
    assert(!zero);
}

pub fn check_startup_discovery_scope_present_rule(buckets: &[u16]) {
    let visible = startup_discovery_scope_present(buckets);
    assert(visible <==> buckets@.len() > 0); // checks startup_discovery_scope_present_rule with startup_discovery_client::check_startup_discovery_scope_present_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let none = startup_discovery_scope_present(&[]);
    assert(!none);
}

pub fn check_startup_discovery_ordinary_cursor_rule(directed: bool) {
    let uses_cursor = startup_discovery_ordinary_cursor(directed);
    assert(uses_cursor != directed); // checks startup_discovery_ordinary_cursor_rule with startup_discovery_client::check_startup_discovery_ordinary_cursor_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let probe = startup_discovery_ordinary_cursor(true);
    assert(!probe);
}

pub fn check_startup_discovery_page_cursor_rule(revision: u64, observed: u64) {
    let stale = startup_discovery_page_and_cursor(&[true], 1, revision, None, Some((observed, &[2u8], &[9u8])));
    assert(stale ==> observed == revision);
    let foreign = startup_discovery_page_and_cursor(&[true, false], 2, 9, None, None);
    assert(!foreign); // checks startup_discovery_page_cursor_rule with startup_discovery_client::check_startup_discovery_page_cursor_rule in startup_discovery::qualified_discovery_rules_preserve_raw_edges
    let exact = startup_discovery_page_and_cursor(&[true], 1, 9, None, None);
    assert(exact);
}

}
