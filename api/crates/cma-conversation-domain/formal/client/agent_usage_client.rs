use cma_conversation_domain::agent_usage::{
    turn_usage_counted, usage_advanced, usage_consumed, usage_generation_opened, usage_observed, usage_sum, usage_summary_source_valid,
    usage_totals, TurnUsage, UsageCounters, UsageProgress, UsageSnapshot, UsageTotals,
};

verus! {

pub fn check_usage_sum() {
    let small = usage_sum(4, 5);
    let limited = usage_sum(18_446_744_073_709_551_615, 1);
    assert(small == 9 && limited == 18_446_744_073_709_551_615); // checks usage_sum_rule with check_usage_sum in agent_usage::generations_add_up_and_never_wrap
}

pub fn check_usage_generation_opened() {
    let current = UsageCounters { closed_input: 10, closed_output: 1, generation: Some(2), input_peak: 5, output_peak: 3, context_used: 7, context_window: Some(100) };
    let next = usage_generation_opened(current, 3);
    let repeated = usage_generation_opened(current, 2);
    assert(next is Some && next->0.closed_input == 15 && next->0.closed_output == 4 && next->0.input_peak == 0 && repeated is None); // checks usage_generation_opened_rule with check_usage_generation_opened in agent_usage::generations_add_up_and_never_wrap
}

pub fn check_usage_observed() {
    let current = UsageCounters { closed_input: 10, closed_output: 1, generation: Some(2), input_peak: 5, output_peak: 3, context_used: 7, context_window: Some(100) };
    let before = UsageCounters { closed_input: 0, closed_output: 0, generation: None, input_peak: 0, output_peak: 0, context_used: 0, context_window: None };
    let next = usage_observed(current, UsageTotals { input_tokens: 9, output_tokens: 2, context_used: 0, context_window: None });
    let early = usage_observed(before, UsageTotals { input_tokens: 9, output_tokens: 2, context_used: 0, context_window: None });
    assert(next is Some && next->0.input_peak == 9 && next->0.output_peak == 3 && next->0.context_used == 7 && early is None); // checks usage_observed_rule with check_usage_observed in agent_usage::a_generation_keeps_its_highest_counters
}

pub fn check_usage_totals() {
    let totals = usage_totals(UsageCounters { closed_input: 10, closed_output: 1, generation: Some(2), input_peak: 5, output_peak: 3, context_used: 7, context_window: Some(100) });
    assert(totals.input_tokens == 15 && totals.output_tokens == 4 && totals.context_used == 7); // checks usage_totals_rule with check_usage_totals in agent_usage::generations_add_up_and_never_wrap
}

pub fn check_usage_summary_source_valid() {
    let last = usage_summary_source_valid(true, 9, 9, true);
    let beyond = usage_summary_source_valid(true, 10, 9, true);
    let foreign = usage_summary_source_valid(false, 9, 9, true);
    assert(last && !beyond && !foreign); // checks usage_summary_source_valid_rule with check_usage_summary_source_valid in agent_usage::a_summary_counts_only_from_its_own_committed_log
}

pub fn check_usage_consumed() {
    let previous = Some(UsageProgress { source_input: 100, source_output: 20, input_tokens: 500, output_tokens: 60, turn: None });
    let later = usage_consumed(previous, true, UsageSnapshot { input_tokens: 130, output_tokens: 25, last_input_tokens: 30, last_output_tokens: 5, counters_reset: false });
    let fallen = usage_consumed(previous, true, UsageSnapshot { input_tokens: 99, output_tokens: 25, last_input_tokens: 30, last_output_tokens: 5, counters_reset: false });
    let other = usage_consumed(previous, false, UsageSnapshot { input_tokens: 99, output_tokens: 25, last_input_tokens: 30, last_output_tokens: 5, counters_reset: false });
    let reset = usage_consumed(previous, true, UsageSnapshot { input_tokens: 0, output_tokens: 0, last_input_tokens: 0, last_output_tokens: 0, counters_reset: true });
    assert(later == Some((30u64, 5u64)) && fallen is None && other == Some((99u64, 25u64)) && reset == Some((0u64, 0u64))); // checks usage_consumed_rule with check_usage_consumed in agent_usage::only_new_consumption_counts
}

pub fn check_turn_usage_counted() {
    let snapshot = UsageSnapshot { input_tokens: 130, output_tokens: 25, last_input_tokens: 40, last_output_tokens: 6, counters_reset: false };
    let previous = Some(UsageProgress { source_input: 100, source_output: 20, input_tokens: 500, output_tokens: 60, turn: Some(TurnUsage { turn_sequence: 4, input_tokens: 50, output_tokens: 7 }) });
    let same = turn_usage_counted(previous, Some(4), true, (30, 5), snapshot);
    let late = turn_usage_counted(previous, Some(9), true, (30, 5), snapshot);
    let first = turn_usage_counted(None, Some(9), false, (130, 25), snapshot);
    let idle = turn_usage_counted(previous, None, true, (30, 5), snapshot);
    assert(same is Some && same->0.input_tokens == 80 && late is Some && late->0.input_tokens == 0 && first is Some && first->0.input_tokens == 40 && idle is Some && idle->0.input_tokens == 50); // checks turn_usage_counted_rule with check_turn_usage_counted in agent_usage::a_turn_gets_only_its_own_consumption
}

pub fn check_usage_advanced() {
    let previous = Some(UsageProgress { source_input: 100, source_output: 20, input_tokens: 500, output_tokens: 60, turn: None });
    let later = usage_advanced(previous, true, false, Some(9), UsageSnapshot { input_tokens: 130, output_tokens: 25, last_input_tokens: 40, last_output_tokens: 6, counters_reset: false });
    let fallen = usage_advanced(previous, true, false, Some(9), UsageSnapshot { input_tokens: 99, output_tokens: 25, last_input_tokens: 40, last_output_tokens: 6, counters_reset: false });
    assert(later is Some && later->0.source_input == 130 && later->0.input_tokens == 530 && later->0.turn is Some && later->0.turn->0.input_tokens == 30 && fallen is None); // checks usage_advanced_rule with check_usage_advanced in agent_usage::only_new_consumption_counts
}

}
