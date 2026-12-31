verus! {

/// The sum of two counts, limited to the largest u64.
pub open spec fn limited_sum(left: u64, right: u64) -> int {
    if left + right > u64::MAX { u64::MAX as int } else { left + right }
}

pub open spec fn usage_sum_rule(left: u64, right: u64, total: u64) -> bool {
    total == limited_sum(left, right)
}

pub open spec fn usage_generation_opened_rule(counters: UsageCounters, generation: u64, opened: Option<UsageCounters>) -> bool {
    let current = counters.generation;
    &&& opened is None <==> current is Some && generation <= current->0
    &&& opened matches Some(next) ==> {
        &&& next.generation == Some(generation) && next.input_peak == 0 && next.output_peak == 0
        &&& next.context_used == 0 && next.context_window is None
        &&& next.closed_input == if current is Some { limited_sum(counters.closed_input, counters.input_peak) } else { counters.closed_input as int }
        &&& next.closed_output == if current is Some { limited_sum(counters.closed_output, counters.output_peak) } else { counters.closed_output as int }
    }
}

pub open spec fn usage_observed_rule(counters: UsageCounters, report: UsageTotals, observed: Option<UsageCounters>) -> bool {
    &&& observed is Some <==> counters.generation is Some
    &&& observed matches Some(next) ==> {
        &&& next.closed_input == counters.closed_input && next.closed_output == counters.closed_output && next.generation == counters.generation
        &&& next.input_peak == if report.input_tokens > counters.input_peak { report.input_tokens } else { counters.input_peak }
        &&& next.output_peak == if report.output_tokens > counters.output_peak { report.output_tokens } else { counters.output_peak }
        &&& next.context_used == if report.context_used > 0 { report.context_used } else { counters.context_used }
        &&& next.context_window == if report.context_window is Some { report.context_window } else { counters.context_window }
    }
}

pub open spec fn usage_totals_rule(counters: UsageCounters, totals: UsageTotals) -> bool {
    &&& totals.input_tokens == limited_sum(counters.closed_input, counters.input_peak)
    &&& totals.output_tokens == limited_sum(counters.closed_output, counters.output_peak)
    &&& totals.context_used == counters.context_used && totals.context_window == counters.context_window
}

pub open spec fn usage_summary_source_valid_rule(same_agent: bool, sequence: u64, last_sequence: u64, timed: bool, valid: bool) -> bool {
    valid <==> same_agent && timed && 0 < sequence <= last_sequence
}

/// An explicit reset reports zero counters.
pub open spec fn reset_to_zero(snapshot: UsageSnapshot) -> bool {
    snapshot.counters_reset && snapshot.input_tokens == 0 && snapshot.output_tokens == 0
}

/// The source counters that a snapshot continues, and zero for another conversation.
pub open spec fn continued(previous: Option<UsageProgress>, same_conversation: bool) -> (u64, u64) {
    if previous is Some && same_conversation { (previous->0.source_input, previous->0.source_output) } else { (0u64, 0u64) }
}

/// The counters fell without an explicit reset.
pub open spec fn usage_ambiguous(previous: Option<UsageProgress>, same_conversation: bool, snapshot: UsageSnapshot) -> bool {
    let source = continued(previous, same_conversation);
    !reset_to_zero(snapshot) && (snapshot.input_tokens < source.0 || snapshot.output_tokens < source.1)
}

/// The tokens that an unambiguous snapshot adds.
pub open spec fn usage_added(previous: Option<UsageProgress>, same_conversation: bool, snapshot: UsageSnapshot) -> (u64, u64) {
    let source = continued(previous, same_conversation);
    if reset_to_zero(snapshot) { (0u64, 0u64) } else {
        ((snapshot.input_tokens - source.0) as u64, (snapshot.output_tokens - source.1) as u64)
    }
}

pub open spec fn usage_consumed_rule(
    previous: Option<UsageProgress>, same_conversation: bool, snapshot: UsageSnapshot, consumed: Option<(u64, u64)>,
) -> bool {
    &&& consumed is None <==> usage_ambiguous(previous, same_conversation, snapshot)
    &&& consumed is Some ==> consumed->0 == usage_added(previous, same_conversation, snapshot)
}

pub open spec fn turn_usage_counted_rule(
    previous: Option<UsageProgress>, active_turn: Option<u64>, same_source_turn: bool, consumed: (u64, u64), snapshot: UsageSnapshot, turn: Option<TurnUsage>,
) -> bool {
    let kept = if previous is Some { previous->0.turn } else { None::<TurnUsage> };
    let continues = kept is Some && active_turn is Some && kept->0.turn_sequence == active_turn->0;
    let start = if continues { (kept->0.input_tokens, kept->0.output_tokens) } else { (0u64, 0u64) };
    let late = !continues && same_source_turn;
    let added = if previous is None { (snapshot.last_input_tokens, snapshot.last_output_tokens) } else if late { (0u64, 0u64) } else { consumed };
    &&& active_turn is None ==> turn == kept
    &&& active_turn is Some ==> {
        &&& turn is Some && turn->0.turn_sequence == active_turn->0
        &&& turn->0.input_tokens == limited_sum(start.0, added.0) && turn->0.output_tokens == limited_sum(start.1, added.1)
    }
}

pub open spec fn usage_advanced_rule(
    previous: Option<UsageProgress>, same_conversation: bool, same_source_turn: bool, active_turn: Option<u64>, snapshot: UsageSnapshot, advanced: Option<UsageProgress>,
) -> bool {
    let added = usage_added(previous, same_conversation, snapshot);
    let total = if previous is Some { (previous->0.input_tokens, previous->0.output_tokens) } else { (0u64, 0u64) };
    &&& advanced is None <==> usage_ambiguous(previous, same_conversation, snapshot)
    &&& advanced matches Some(next) ==> {
        &&& next.source_input == snapshot.input_tokens && next.source_output == snapshot.output_tokens
        &&& next.input_tokens == limited_sum(total.0, added.0) && next.output_tokens == limited_sum(total.1, added.1)
        &&& turn_usage_counted_rule(previous, active_turn, same_source_turn, added, snapshot, next.turn)
    }
}

}
