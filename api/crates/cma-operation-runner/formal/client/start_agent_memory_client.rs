use cma_operation_runner::fenced_timeout::start_agent_memory::*;
use cma_operation_runner::fenced_timeout::start_agent_rules::{MemoryStartupCheckout, MemoryStartupLease};
use cma_sandbox_domain::lease::ActiveOpLease;
use vstd::prelude::*;

verus! {

pub open spec fn compare_answer<A, B, F: FnOnce(A, B) -> bool>(
    call: F, pair: (A, B), answer: bool,
) -> bool {
    &&& call.ensures(pair, answer)
    &&& (forall |other: bool| #[trigger] call.ensures(pair, other) ==> other == answer)
}

pub fn check_memory_startup_claim_step(lease: &ActiveOpLease) {
    let checkout = MemoryStartupCheckout::Materialize { base: "base", revision: 17 };
    let written = memory_startup_claim_step(MemoryStartupClaimFacts {
        placed: true,
        agent: Some(Some(3u8)),
        receiver: Some(Some(Some(7u64))),
        due: Some(true),
        parents: Some(Some(5u8)),
        journal: Some(Some(9u8)),
        lease_choice: Some(MemoryStartupLease::Reacquire(lease)),
        built_lease: Some(Some(lease)),
        checkout: Some(checkout),
    });
    let missing = memory_startup_claim_step(MemoryStartupClaimFacts::<u8, u8, u8> {
        placed: true,
        agent: None,
        receiver: None,
        due: None,
        parents: None,
        journal: None,
        lease_choice: None,
        built_lease: None,
        checkout: None,
    });
    let refused = memory_startup_claim_step(MemoryStartupClaimFacts::<u8, u8, u8> {
        placed: true,
        agent: Some(None),
        receiver: None,
        due: None,
        parents: None,
        journal: None,
        lease_choice: None,
        built_lease: None,
        checkout: None,
    });
    assert(written == MemoryStartupClaimStep::Write(lease, checkout) && missing == MemoryStartupClaimStep::ReadAgent && refused == MemoryStartupClaimStep::Decline); // checks memory_startup_claim_step_result with start_agent_memory_client::check_memory_startup_claim_step in start_agent_memory::memory_startup_claim_selects_exact_write_only_after_the_lease_and_checkout
}

fn logs_equal(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn logs_blocked(left: &u8, right: &u8) -> (same: bool)
    requires false,
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn check_memory_ready_logs_match() {
    let left = 7u8;
    let right = 8u8;
    let original = [&left, &right];
    let paired = Some((Some(&left), Some(&right)));
    let swapped = Some((Some(&right), Some(&left)));
    let half = Some((None, Some(&right)));
    proof {
        assert(compare_answer(logs_equal, (&left, &left), true));
        assert(compare_answer(logs_equal, (&right, &right), true));
        assert(compare_answer(logs_equal, (&left, &right), false));
        assert(compare_answer(logs_equal, (&right, &left), false));
        assert(memory_ready_log_comparable(original, paired, logs_equal));
        assert(memory_ready_log_comparable(original, swapped, logs_equal));
        assert(memory_ready_log_comparable(original, None, logs_blocked));
        assert(memory_ready_log_comparable(original, half, logs_blocked));
    }
    let matched = memory_ready_logs_match(original, paired, logs_equal);
    let mismatch = memory_ready_logs_match(original, swapped, logs_equal);
    let absent = memory_ready_logs_match(original, None, logs_blocked);
    let incomplete = memory_ready_logs_match(original, half, logs_blocked);
    assert(matched && !mismatch && !absent && !incomplete); // checks memory_ready_logs_result with start_agent_memory_client::check_memory_ready_logs_match in start_agent_memory::memory_ready_record_comparisons_use_both_logs_the_event_and_original_command
}

fn event_equal(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn event_blocked(left: &u8, right: &u8) -> (same: bool)
    requires false,
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn check_memory_ready_event_matches() {
    let original = 7u8;
    let hit = [8u8, 7u8, 9u8];
    let miss = [8u8, 9u8];
    let hit_events = &hit[..];
    let miss_events = &miss[..];
    proof {
        assert(hit_events@.len() == 3 && hit_events@[0] == 8 && hit_events@[1] == 7 && hit_events@[2] == 9);
        assert(miss_events@.len() == 2 && miss_events@[0] == 8 && miss_events@[1] == 9);
        assert(compare_answer(event_equal, (&original, &hit_events@[0]), false));
        assert(compare_answer(event_equal, (&original, &hit_events@[1]), true));
        assert(compare_answer(event_equal, (&original, &hit_events@[2]), false));
        assert(compare_answer(event_equal, (&original, &miss_events@[0]), false));
        assert(compare_answer(event_equal, (&original, &miss_events@[1]), false));
        assert(memory_ready_event_comparable(&original, Some(hit_events), event_equal));
        assert(memory_ready_event_comparable(&original, Some(miss_events), event_equal));
        assert(memory_ready_event_comparable(&original, None, event_blocked));
    }
    let found = memory_ready_event_matches(&original, Some(hit_events), event_equal);
    let missed = memory_ready_event_matches(&original, Some(miss_events), event_equal);
    let absent = memory_ready_event_matches(&original, None, event_blocked);
    assert(found && !missed && !absent); // checks memory_ready_event_result with start_agent_memory_client::check_memory_ready_event_matches in start_agent_memory::memory_ready_record_comparisons_use_both_logs_the_event_and_original_command
}

fn command_equal(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn command_blocked(left: &u8, right: &u8) -> (same: bool)
    requires false,
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn check_memory_ready_command_matches() {
    let expected = 7u8;
    let observed = 7u8;
    let other = 8u8;
    let exact = Some((Some(1u64), &expected, Some(&observed)));
    let shifted = Some((Some(2u64), &expected, Some(&observed)));
    let different = Some((Some(1u64), &expected, Some(&other)));
    let unreleased = Some((None, &expected, Some(&observed)));
    let unread = Some((Some(1u64), &expected, None));
    proof {
        assert(compare_answer(command_equal, (&expected, &observed), true));
        assert(compare_answer(command_equal, (&expected, &other), false));
        assert(memory_ready_command_comparable(None, command_blocked));
        assert(memory_ready_command_comparable(exact, command_equal));
        assert(memory_ready_command_comparable(shifted, command_equal));
        assert(memory_ready_command_comparable(different, command_equal));
        assert(memory_ready_command_comparable(unreleased, command_equal));
        assert(memory_ready_command_comparable(unread, command_equal));
    }
    let absent = memory_ready_command_matches(1, None, command_blocked);
    let matched = memory_ready_command_matches(1, exact, command_equal);
    let fence = memory_ready_command_matches(1, shifted, command_equal);
    let mismatch = memory_ready_command_matches(1, different, command_equal);
    let missing_release = memory_ready_command_matches(1, unreleased, command_equal);
    let missing_command = memory_ready_command_matches(1, unread, command_equal);
    assert(absent && matched && !fence && !mismatch && !missing_release && !missing_command); // checks memory_ready_command_result with start_agent_memory_client::check_memory_ready_command_matches in start_agent_memory::memory_ready_record_comparisons_use_both_logs_the_event_and_original_command
}

fn agent_equal(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn agent_blocked(left: &u8, right: &u8) -> (same: bool)
    requires false,
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn check_memory_startup_current_agent_matches() {
    let claimed = 7u8;
    let same = 7u8;
    let other = 8u8;
    proof {
        assert(compare_answer(agent_equal, (&claimed, &same), true));
        assert(compare_answer(agent_equal, (&claimed, &other), false));
    }
    let accepted = memory_startup_current_agent_matches(&claimed, Some(&same), None, None, agent_equal);
    let mismatch = memory_startup_current_agent_matches(&claimed, Some(&other), None, None, agent_equal);
    let sandbox = memory_startup_current_agent_matches(&claimed, Some(&same), Some(1), None, agent_equal);
    let workspace = memory_startup_current_agent_matches(&claimed, Some(&same), None, Some(1), agent_equal);
    let absent = memory_startup_current_agent_matches(&claimed, None, None, None, agent_blocked);
    assert(accepted && !mismatch && !sandbox && !workspace && !absent); // checks memory_startup_current_agent_result with start_agent_memory_client::check_memory_startup_current_agent_matches in start_agent_memory::memory_ready_record_comparisons_use_both_logs_the_event_and_original_command
}

}
