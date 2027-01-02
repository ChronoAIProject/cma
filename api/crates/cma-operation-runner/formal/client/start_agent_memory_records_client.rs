use cma_operation_runner::fenced_timeout::start_agent_memory::*;
use vstd::prelude::*;

verus! {

pub fn check_memory_ready_logs() {
    let compare = |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b };
    let first = 10u64;
    let second = 20u64;
    let exact = memory_ready_logs_match([&first, &second], Some((Some(&first), Some(&second))), compare);
    let misplaced = memory_ready_logs_match([&first, &second], Some((Some(&second), Some(&first))), compare);
    let absent = memory_ready_logs_match([&first, &second], Some((Some(&first), None)), compare);
    assert(exact && !misplaced && !absent); // checks memory_ready_logs_result with start_agent_memory_records_client::check_memory_ready_logs in start_agent_memory::memory_ready_record_comparisons_use_both_logs_the_event_and_original_command
}

fn ready_event_equal(expected: &u64, observed: &u64) -> (matches: bool)
    ensures matches == (*expected == *observed),
{
    *expected == *observed
}

pub fn check_memory_ready_event() {
    let event = 20u64;
    let exact: &[u64] = &[20u64];
    let foreign: &[u64] = &[30u64];
    proof {
        assert(exact@.len() == 1 && exact@[0] == event);
        assert(foreign@.len() == 1 && foreign@[0] == 30);
        assert(ready_event_equal.ensures((&event, &exact@[0]), true));
        assert(!ready_event_equal.ensures((&event, &exact@[0]), false));
        assert(!ready_event_equal.ensures((&event, &foreign@[0]), true));
    }
    let accepted = memory_ready_event_matches(&event, Some(exact), ready_event_equal);
    let changed = memory_ready_event_matches(&event, Some(foreign), ready_event_equal);
    let absent = memory_ready_event_matches(&event, None, ready_event_equal);
    assert(accepted && !changed && !absent); // checks memory_ready_event_result with start_agent_memory_records_client::check_memory_ready_event in start_agent_memory::memory_ready_record_comparisons_use_both_logs_the_event_and_original_command
}

pub fn check_memory_ready_command() {
    let compare = |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b };
    let original = 20u64;
    let other = 21u64;
    let absent = memory_ready_command_matches(7, None, compare);
    let exact = memory_ready_command_matches(7, Some((Some(7), &original, Some(&original))), compare);
    let stale = memory_ready_command_matches(7, Some((Some(6), &original, Some(&original))), compare);
    let missing = memory_ready_command_matches(7, Some((Some(7), &original, None)), compare);
    let changed = memory_ready_command_matches(7, Some((Some(7), &original, Some(&other))), compare);
    assert(absent && exact && !stale && !missing && !changed); // checks memory_ready_command_result with start_agent_memory_records_client::check_memory_ready_command in start_agent_memory::memory_ready_record_comparisons_use_both_logs_the_event_and_original_command
}

pub fn check_memory_startup_current_agent() {
    let compare = |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b };
    let claimed = 20u64;
    let other = 21u64;
    let exact = memory_startup_current_agent_matches(&claimed, Some(&claimed), None, None, compare);
    let changed = memory_startup_current_agent_matches(&claimed, Some(&other), None, None, compare);
    let sandbox = memory_startup_current_agent_matches(&claimed, Some(&claimed), Some(7), None, compare);
    let workspace = memory_startup_current_agent_matches(&claimed, Some(&claimed), None, Some(8), compare);
    let missing = memory_startup_current_agent_matches(&claimed, None, None, None, compare);
    assert(exact && !changed && !sandbox && !workspace && !missing); // checks memory_startup_current_agent_result with start_agent_memory_records_client::check_memory_startup_current_agent in start_agent_memory::memory_ready_record_comparisons_use_both_logs_the_event_and_original_command
}

proof fn memory_ready_logs_match_has_one_answer<'a, Log, Eq: Fn(&'a Log, &'a Log) -> bool>(
    original: [&'a Log; 2], observed: Option<(Option<&'a Log>, Option<&'a Log>)>, compare: Eq,
    first: bool, second: bool,
)
    requires memory_ready_log_comparable(original, observed, compare),
        memory_ready_logs_result(original, observed, compare, first),
        memory_ready_logs_result(original, observed, compare, second),
    ensures first == second,
{}

proof fn memory_ready_event_matches_has_one_answer<'a, Event, Eq: Fn(&'a Event, &'a Event) -> bool>(
    original: &'a Event, observed: Option<&'a [Event]>, compare: Eq, first: bool, second: bool,
)
    requires memory_ready_event_comparable(original, observed, compare),
        memory_ready_event_result(original, observed, compare, first),
        memory_ready_event_result(original, observed, compare, second),
    ensures first == second,
{
    if let Some(events) = observed {
        if first && !second {
            let at = choose |at: int| 0 <= at < events@.len()
                && compare.ensures((original, &events@[at]), first);
            assert(compare.ensures((original, &events@[at]), second));
        } else if second && !first {
            let at = choose |at: int| 0 <= at < events@.len()
                && compare.ensures((original, &events@[at]), second);
            assert(compare.ensures((original, &events@[at]), first));
        }
    }
}

proof fn memory_ready_command_matches_has_one_answer<'a, Command, Eq: FnOnce(&'a Command, &'a Command) -> bool>(
    fence: u64, original: Option<(Option<u64>, &'a Command, Option<&'a Command>)>,
    compare: Eq, first: bool, second: bool,
)
    requires memory_ready_command_comparable(original, compare),
        memory_ready_command_result(fence, original, compare, first),
        memory_ready_command_result(fence, original, compare, second),
    ensures first == second,
{}

proof fn memory_startup_current_agent_matches_has_one_answer<'a, Agent, Eq: FnOnce(&'a Agent, &'a Agent) -> bool>(
    claimed: &'a Agent, observed: Option<&'a Agent>, sandbox: Option<u64>, workspace: Option<u64>,
    compare: Eq, first: bool, second: bool,
)
    requires memory_ready_exact_record_comparable(claimed, observed, compare),
        memory_startup_current_agent_result(claimed, observed, sandbox, workspace, compare, first),
        memory_startup_current_agent_result(claimed, observed, sandbox, workspace, compare, second),
    ensures first == second,
{}

}
