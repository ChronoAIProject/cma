use cma_operation_runner::fenced_timeout::provision_live_funding_rules::{
    live_funding_allocation_fits, live_funding_entry_matches, live_funding_past_margin,
    live_funding_prior_blocks, live_funding_ready_to_reserve, live_funding_retry_scheduled,
    live_funding_same_generation, live_funding_selection_result, live_funding_stops,
    live_funding_backoff, live_funding_saturated, live_generation_replaced,
    funding_jitter_prefix, provision_funding_jitter, provision_funding_jitter_result,
    provision_live_coverage, provision_live_funding, provision_live_funding_failure,
    provision_live_funding_failure_result, provision_live_funding_result, LiveCoverageAction,
    LiveCoverageObservation, LiveFundingAction, LiveFundingAllocation, LiveFundingFailure,
    LiveFundingFailureAction,
    LiveFundingEntry, LiveFundingObservation, LiveFundingQuoteAnswer, LiveFundingSelection,
    LiveFundingWindow,
};
use vstd::prelude::*;

verus! {

fn same_allocation() -> (result: LiveFundingAllocation)
    ensures
        result.cpu_millis == 10,
        result.memory_mib == 20,
        result.disk_gib == 30,
{
    LiveFundingAllocation { cpu_millis: 10, memory_mib: 20, disk_gib: 30 }
}

fn funded_window(generation: u64, until: u64) -> (result: LiveFundingWindow)
    ensures
        result.generation == generation,
        result.covered_until == until,
        result.allocation.cpu_millis == 10,
        result.allocation.memory_mib == 20,
        result.allocation.disk_gib == 30,
{
    LiveFundingWindow { generation, covered_until: until, allocation: same_allocation() }
}

fn selection(
    generation: u64,
    current_generation: u64,
    unbilled: Option<u64>,
    current: Option<LiveFundingWindow>,
    retained: usize,
    has_quote: bool,
    required: LiveFundingAllocation,
) -> (result: LiveFundingSelection)
    ensures
        result.generation == generation,
        result.current_generation == current_generation,
        result.unbilled_generation == unbilled,
        result.current == current,
        result.retained_count == retained,
        result.has_quote == has_quote,
        result.required.cpu_millis == required.cpu_millis,
        result.required.memory_mib == required.memory_mib,
        result.required.disk_gib == required.disk_gib,
        result.now == 100,
{
    LiveFundingSelection {
        generation,
        current_generation,
        unbilled_generation: unbilled,
        current,
        retained_count: retained,
        has_quote,
        required,
        now: 100,
    }
}

fn entry<'a>(
    owner_left: &'a str,
    owner_right: &'a str,
    sandbox_left: &'a str,
    sandbox_right: &'a str,
    unbilled: Option<u64>,
    stopped: bool,
    retry_at: u64,
    has_last_error: bool,
    current_generation: u64,
) -> (result: LiveFundingEntry<'a>)
    ensures
        result.owner.0@ == owner_left@,
        result.owner.1@ == owner_right@,
        result.sandbox.0@ == sandbox_left@,
        result.sandbox.1@ == sandbox_right@,
        result.generation == 4,
        result.current_generation == current_generation,
        result.unbilled_generation == unbilled,
        result.stopped == stopped,
        result.retry_at == retry_at,
        result.has_last_error == has_last_error,
        result.now == 100,
{
    LiveFundingEntry {
        owner: (owner_left, owner_right),
        sandbox: (sandbox_left, sandbox_right),
        generation: 4,
        current_generation,
        unbilled_generation: unbilled,
        stopped,
        retry_at,
        has_last_error,
        now: 100,
    }
}

pub fn check_provision_live_funding() {
    let action = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
        reply: LiveFundingQuoteAnswer::Refused { error: 7u8, not_enrolled: true },
        current: false,
        pending: false,
        retained: 0,
    });
    assert(action == LiveFundingAction::SaveExclusion); // checks provision_live_funding_result with provision_live_funding_client::check_provision_live_funding in fenced_timeout::provision_live_funding::live_selection_orders_preflight_generation_margin_and_exclusion
}

pub fn check_load_creates_uses_or_refuses_the_same_error() {
    let created = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Load(Ok(None)));
    let used = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Load(Ok(Some(9u8))));
    let failed = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Load(Err(7u8)));
    assert(created == LiveFundingAction::CreateState);
    assert(used == LiveFundingAction::UseState(9u8));
    assert(failed == LiveFundingAction::Refuse(7u8));
    assert(failed != LiveFundingAction::Refuse(4u8));
}

pub fn check_identity_mismatch_wins() {
    let owner_record = entry("owner", "other", "sandbox", "sandbox", Some(4), true, 200, true, 4);
    let owner = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(owner_record));
    let sandbox_record = entry("owner", "owner", "sandbox", "other", Some(4), true, 200, true, 4);
    let sandbox = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(sandbox_record));
    proof! {
        reveal_strlit("owner");
        reveal_strlit("other");
        reveal_strlit("sandbox");
    }
    assert(owner == LiveFundingAction::RefuseIdentity);
    assert(sandbox == LiveFundingAction::RefuseIdentity);
}

pub fn check_unbilled_wins_over_stopped_and_retry() {
    proof! {
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal(provision_live_funding_result);
        reveal(live_funding_entry_matches);
        reveal(live_funding_same_generation);
        reveal(live_funding_stops);
        reveal(live_funding_retry_scheduled);
    }
    let action = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(entry("owner", "owner", "sandbox", "sandbox", Some(4), true, 200, true, 4)));
    assert(action == LiveFundingAction::ReturnUnbilled);
}

pub fn check_other_unbilled_generation_is_not_returned() {
    proof! {
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal(provision_live_funding_result);
        reveal(live_funding_entry_matches);
        reveal(live_funding_same_generation);
        reveal(live_funding_stops);
        reveal(live_funding_retry_scheduled);
    }
    let action = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(entry("owner", "owner", "sandbox", "sandbox", Some(3), true, 200, true, 4)));
    assert(action == LiveFundingAction::RefuseStopped);
}

pub fn check_stopped_wins_over_a_scheduled_retry() {
    proof! {
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal(provision_live_funding_result);
        reveal(live_funding_entry_matches);
        reveal(live_funding_same_generation);
        reveal(live_funding_stops);
        reveal(live_funding_retry_scheduled);
    }
    let action = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(entry("owner", "owner", "sandbox", "sandbox", None, true, 200, true, 4)));
    assert(action == LiveFundingAction::RefuseStopped);
}

pub fn check_stopped_requires_the_same_generation() {
    proof! {
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal(provision_live_funding_result);
        reveal(live_funding_entry_matches);
        reveal(live_funding_same_generation);
        reveal(live_funding_stops);
        reveal(live_funding_retry_scheduled);
    }
    let action = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(entry("owner", "owner", "sandbox", "sandbox", None, true, 50, false, 3)));
    assert(action == LiveFundingAction::Fund);
}

pub fn check_retry_equality_and_a_missing_error_fund() {
    proof! {
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal(provision_live_funding_result);
        reveal(live_funding_entry_matches);
        reveal(live_funding_same_generation);
        reveal(live_funding_stops);
        reveal(live_funding_retry_scheduled);
    }
    let equal = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(entry("owner", "owner", "sandbox", "sandbox", None, false, 100, true, 4)));
    let quiet = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(entry("owner", "owner", "sandbox", "sandbox", None, false, 200, false, 4)));
    let scheduled = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Entry(entry("owner", "owner", "sandbox", "sandbox", None, false, 101, true, 4)));
    assert(equal == LiveFundingAction::Fund);
    assert(quiet == LiveFundingAction::Fund);
    assert(scheduled == LiveFundingAction::RetryScheduled);
}

pub fn check_pending_before_generation() {
    let present = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Pending(true));
    let absent = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Pending(false));
    assert(present == LiveFundingAction::RecoverPending);
    assert(absent == LiveFundingAction::ReadGeneration);
}

pub fn check_unbilled_selection_wins_over_overflow() {
    proof! {
        reveal(live_funding_selection_result);
        reveal(live_funding_ready_to_reserve);
        reveal(live_funding_prior_blocks);
        reveal(live_funding_allocation_fits);
        reveal(live_funding_past_margin);
        reveal(live_generation_replaced);
    }
    let action = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, u64::MAX, Some(3), None, 0, false, same_allocation())));
    assert(action == LiveFundingAction::StartUnbilledGeneration(4));
}

pub fn check_generation_overflow_and_a_skipped_successor() {
    proof! {
        reveal(live_funding_selection_result);
        reveal(live_funding_ready_to_reserve);
        reveal(live_funding_prior_blocks);
        reveal(live_funding_allocation_fits);
        reveal(live_funding_past_margin);
        reveal(live_generation_replaced);
    }
    let overflow = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(0, u64::MAX, None, None, 0, false, same_allocation())));
    let skipped = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(6, 4, None, None, 0, false, same_allocation())));
    assert(overflow == LiveFundingAction::GenerationOverflow);
    assert(skipped == LiveFundingAction::WrongGeneration);
}

pub fn check_next_generation_prior_coverage_and_the_equal_edge() {
    proof! {
        reveal(live_funding_selection_result);
        reveal(live_funding_ready_to_reserve);
        reveal(live_funding_prior_blocks);
        reveal(live_funding_allocation_fits);
        reveal(live_funding_past_margin);
        reveal(live_generation_replaced);
    }
    let clear = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(5, 4, None, None, 0, false, same_allocation())));
    let retained = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(5, 4, None, None, 1, false, same_allocation())));
    let open = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(5, 4, None, Some(funded_window(9, 101)), 0, false, same_allocation())));
    let edge = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(5, 4, None, Some(funded_window(9, 100)), 0, false, same_allocation())));
    assert(clear == LiveFundingAction::StartReplacementGeneration(5));
    assert(retained == LiveFundingAction::PriorCoverage);
    assert(open == LiveFundingAction::PriorCoverage);
    assert(edge == LiveFundingAction::StartReplacementGeneration(5));
}

pub fn check_allocation_before_expiry() {
    proof! {
        reveal(live_funding_selection_result);
        reveal(live_funding_ready_to_reserve);
        reveal(live_funding_prior_blocks);
        reveal(live_funding_allocation_fits);
        reveal(live_funding_past_margin);
        reveal(live_generation_replaced);
    }
    let required = LiveFundingAllocation { cpu_millis: 11, memory_mib: 20, disk_gib: 30 };
    let short = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, Some(funded_window(4, 50)), 0, true, required)));
    let expired = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, Some(funded_window(4, 100)), 0, true, same_allocation())));
    assert(short == LiveFundingAction::InsufficientAllocation);
    assert(expired == LiveFundingAction::ExpiredCoverage);
}

pub fn check_exact_margin_backlog_and_missing_quote() {
    proof! {
        reveal(live_funding_selection_result);
        reveal(live_funding_ready_to_reserve);
        reveal(live_funding_prior_blocks);
        reveal(live_funding_allocation_fits);
        reveal(live_funding_past_margin);
        reveal(live_generation_replaced);
    }
    let margin = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, Some(funded_window(4, 130)), 0, true, same_allocation())));
    let past = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, Some(funded_window(4, 131)), 32, true, same_allocation())));
    let backlog = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, Some(funded_window(4, 130)), 32, true, same_allocation())));
    let room = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, Some(funded_window(4, 130)), 31, true, same_allocation())));
    let quote = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, Some(funded_window(4, 130)), 0, false, same_allocation())));
    let current = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, None, 0, true, same_allocation())));
    let foreign = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Select(selection(4, 4, None, Some(funded_window(3, 1000)), 0, true, same_allocation())));
    assert(margin == LiveFundingAction::CommitPending);
    assert(past == LiveFundingAction::Funded);
    assert(backlog == LiveFundingAction::EvidenceBacklog);
    assert(room == LiveFundingAction::CommitPending);
    assert(quote == LiveFundingAction::GetQuote);
    assert(current == LiveFundingAction::GetQuote);
    assert(foreign == LiveFundingAction::CommitPending);
}

pub fn check_quote_offer_and_enrollment_boundaries() {
    let offered = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
        reply: LiveFundingQuoteAnswer::Offered(9u8),
        current: true,
        pending: true,
        retained: 4,
    });
    let current = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
        reply: LiveFundingQuoteAnswer::Refused { error: 7u8, not_enrolled: true },
        current: true,
        pending: false,
        retained: 0,
    });
    let pending = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
        reply: LiveFundingQuoteAnswer::Refused { error: 7u8, not_enrolled: true },
        current: false,
        pending: true,
        retained: 0,
    });
    let retained = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
        reply: LiveFundingQuoteAnswer::Refused { error: 7u8, not_enrolled: true },
        current: false,
        pending: false,
        retained: 1,
    });
    let enrolled = provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
        reply: LiveFundingQuoteAnswer::Refused { error: 7u8, not_enrolled: false },
        current: false,
        pending: false,
        retained: 0,
    });
    assert(offered == LiveFundingAction::CheckQuote(9u8));
    assert(current == LiveFundingAction::Refuse(7u8));
    assert(pending == LiveFundingAction::Refuse(7u8));
    assert(retained == LiveFundingAction::Refuse(7u8));
    assert(enrolled == LiveFundingAction::Refuse(7u8));
    assert(enrolled != LiveFundingAction::Refuse(4u8));
}

pub fn check_provision_live_coverage() {
    let error: u8 = 7;
    let other: u8 = 4;
    let failed = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Funded(Err(error)));
    assert(failed == LiveCoverageAction::RecordFailure(error) && failed != LiveCoverageAction::RecordFailure(other)); // checks provision_live_coverage_result with provision_live_funding_client::check_provision_live_coverage in fenced_timeout::provision_live_funding::post_fund_keeps_the_original_failure_then_the_retained_window
}

pub fn check_successful_fund_reads_the_window() {
    let action = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Funded(Ok(())));
    assert(action == LiveCoverageAction::ReadWindow);
}

pub fn check_matching_unbilled_generation_returns_before_the_window() {
    let action = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::AfterFund {
        unbilled_generation: Some(4),
        requested_generation: 4,
        current: Some(9u8),
    });
    assert(action == LiveCoverageAction::ReturnUnbilled);
}

pub fn check_raw_unbilled_generation_samples_only_the_retained_window() {
    let other = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::AfterFund {
        unbilled_generation: Some(3),
        requested_generation: 4,
        current: Some(9u8),
    });
    let absent = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::AfterFund {
        unbilled_generation: None,
        requested_generation: 4,
        current: Some(9u8),
    });
    let missing = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::AfterFund {
        unbilled_generation: None,
        requested_generation: 4,
        current: None,
    });
    let mismatched = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::AfterFund {
        unbilled_generation: Some(3),
        requested_generation: 4,
        current: None,
    });
    assert(other == LiveCoverageAction::SampleClock(9u8));
    assert(other != LiveCoverageAction::SampleClock(4u8));
    assert(absent == LiveCoverageAction::SampleClock(9u8));
    assert(missing == LiveCoverageAction::MissingWindow);
    assert(mismatched == LiveCoverageAction::MissingWindow);
}

pub fn check_future_window_returns_the_cutoff_without_a_deadline() {
    let sampled = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::AfterFund {
        unbilled_generation: None,
        requested_generation: 4,
        current: Some(9u8),
    });
    let unbound = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Live {
        until: 700,
        bound: false,
        window: 9u8,
    });
    let bound = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Live {
        until: 700,
        bound: true,
        window: 9u8,
    });
    assert(sampled == LiveCoverageAction::SampleClock(9u8));
    assert(unbound == LiveCoverageAction::ReturnCutoff(700));
    assert(bound == LiveCoverageAction::QualifyRuntime(700, 9u8));
}

pub fn check_bound_runtime_deadline_before_the_original_cutoff() {
    let deadline = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Runtime(700, Ok(Some(8u8))));
    let missing = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Runtime(700, Ok(None)));
    let runtime = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Runtime(700, Err(7u8)));
    let refused = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Deadline(700, Err(7u8)));
    let released = provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Deadline(700, Ok(())));
    assert(deadline == LiveCoverageAction::SetDeadline(700, 8u8));
    assert(missing == LiveCoverageAction::Conflict);
    assert(runtime == LiveCoverageAction::Refuse(7u8));
    assert(runtime != LiveCoverageAction::Refuse(4u8));
    assert(refused == LiveCoverageAction::Refuse(7u8));
    assert(released == LiveCoverageAction::ReturnCutoff(700));
}

pub fn check_provision_live_funding_failure() {
    let error = 7u8;
    let skipped = provision_live_funding_failure(LiveFundingFailure::<u8>::Conflict, 0, 3, 100);
    let limited = provision_live_funding_failure(LiveFundingFailure::RateLimited(&error, 9), 0, 3, 100);
    let other = provision_live_funding_failure(LiveFundingFailure::Other(&error), 0, 3, 100);
    let capped = provision_live_funding_failure(LiveFundingFailure::Other(&error), u32::MAX, 0, 100);
    proof! {
        reveal(provision_live_funding_failure_result);
        reveal(live_funding_backoff);
        reveal(live_funding_saturated);
    }
    assert(limited matches LiveFundingFailureAction::Save { error: saved, attempts, retry_at } && saved == &error && attempts == 1 && retry_at == 109);
    assert(other matches LiveFundingFailureAction::Save { error: saved, attempts, retry_at } && saved == &error && attempts == 1 && retry_at == 105);
    assert(capped matches LiveFundingFailureAction::Save { error: saved, attempts, retry_at } && saved == &error && attempts == u32::MAX && retry_at == 160);
    assert(skipped is Skip); // checks provision_live_funding_failure_result with provision_live_funding_client::check_provision_live_funding_failure in fenced_timeout::provision_live_funding::funding_conflict_skips_and_other_failures_save_one_attempt
}

pub fn check_provision_funding_jitter() {
    proof! {
        reveal_with_fuel(funding_jitter_prefix, 2);
        reveal(provision_funding_jitter_result);
    }
    let empty = provision_funding_jitter(&[]);
    let one = provision_funding_jitter(&[5]);
    assert(empty == 0 && one == 2); // checks provision_funding_jitter_result with provision_live_funding_client::check_provision_funding_jitter in fenced_timeout::provision_live_funding::funding_jitter_is_the_operation_bytes_mod_three
}

}
