use cma_core_store::agent_log_codec::turn::LogEvent;
use cma_core_store::agent_output_telemetry::rules::*;
use vstd::prelude::*;

verus! {

fn check_record_refusal(unavailable: bool, stale: bool, capacity: bool, target: bool) {
    let first = record_refusal(RefusalEvidence { unavailable: true, stale_generation: stale, capacity, target_changed: target });
    let second = record_refusal(RefusalEvidence { unavailable: false, stale_generation: true, capacity, target_changed: target });
    let third = record_refusal(RefusalEvidence { unavailable: false, stale_generation: false, capacity: true, target_changed: target });
    let fourth = record_refusal(RefusalEvidence { unavailable: false, stale_generation: false, capacity: false, target_changed: true });
    let none = record_refusal(RefusalEvidence { unavailable: false, stale_generation: false, capacity: false, target_changed: false });
    assert((first matches RecordRefusal::Unavailable) && (second matches RecordRefusal::StaleGeneration) && (third matches RecordRefusal::Capacity) && (fourth matches RecordRefusal::TargetChanged) && (none matches RecordRefusal::Other)); // checks record_refusal_rule with check_record_refusal in agent_output_telemetry::known_refusals_are_told_apart_in_order
}

fn check_attempt_name() {
    let recorded = attempt_name(None);
    let unavailable = attempt_name(Some(RecordRefusal::Unavailable));
    let stale = attempt_name(Some(RecordRefusal::StaleGeneration));
    let capacity = attempt_name(Some(RecordRefusal::Capacity));
    let target = attempt_name(Some(RecordRefusal::TargetChanged));
    let other = attempt_name(Some(RecordRefusal::Other));
    assert(recorded@ == "recorded"@ && unavailable@ == "unavailable"@ && stale@ == "stale_generation"@ && capacity@ == "capacity"@ && target@ == "rejected"@ && other@ == "rejected"@); // checks attempt_name_rule with check_attempt_name in agent_output_telemetry::attempts_keep_their_five_labels
}

fn names() -> (names: TerminalOutcomes<u8>)
    ensures
        names.recorded == 0 && names.unknown_commit == 1 && names.unavailable == 2,
        names.owner_changed == 3 && names.target_changed == 4 && names.aborted == 5,
{
    TerminalOutcomes { recorded: 0, unknown_commit: 1, unavailable: 2, owner_changed: 3, target_changed: 4, aborted: 5 }
}

fn check_refusal_outcome() {
    let unavailable = refusal_outcome(RecordRefusal::Unavailable, names());
    let stale = refusal_outcome(RecordRefusal::StaleGeneration, names());
    let target = refusal_outcome(RecordRefusal::TargetChanged, names());
    let capacity = refusal_outcome(RecordRefusal::Capacity, names());
    let other = refusal_outcome(RecordRefusal::Other, names());
    assert(unavailable == 2 && stale == 3 && target == 4 && capacity == 5 && other == 5); // checks refusal_outcome_rule with check_refusal_outcome in agent_output_telemetry::a_refusal_uses_the_callers_name
}

fn check_terminal_outcome(unknown: bool) {
    let closed = terminal_outcome(true, Some(RecordRefusal::Unavailable), unknown, names());
    let uncertain = terminal_outcome(false, Some(RecordRefusal::Unavailable), true, names());
    let unavailable = terminal_outcome(false, Some(RecordRefusal::Unavailable), false, names());
    let full = terminal_outcome(false, Some(RecordRefusal::Capacity), true, names());
    let open = terminal_outcome(false, None, unknown, names());
    assert(closed == 0 && uncertain == 1 && unavailable == 2 && full == 5 && open == 4); // checks terminal_outcome_rule with check_terminal_outcome in agent_output_telemetry::an_unknown_commit_stays_visible_until_the_turn_is_closed
}

fn check_retry_outcome() {
    let uncertain = retry_outcome(true, names());
    let unavailable = retry_outcome(false, names());
    assert(uncertain == 1 && unavailable == 2); // checks retry_outcome_rule with check_retry_outcome in agent_output_telemetry::a_retry_is_named_after_an_unknown_commit
}

fn check_record_retry(count: u16)
    requires
        count < u16::MAX,
{
    let uncertain = record_retry(RetryRecord { count, unknown_commit: false }, true);
    let kept = record_retry(RetryRecord { count, unknown_commit: true }, false);
    let known = record_retry(RetryRecord { count, unknown_commit: false }, false);
    let full = record_retry(RetryRecord { count: u16::MAX, unknown_commit: false }, false);
    assert(uncertain.count == count + 1 && uncertain.unknown_commit && kept.count == count + 1 && kept.unknown_commit && !known.unknown_commit && full.count == u16::MAX); // checks retry_record_rule with check_record_retry in agent_output_telemetry::retries_are_counted_to_the_limit_and_keep_an_unknown_commit
}

fn check_first_known(first: u64, second: u64) {
    let kept = first_known(Some(first), Some(second));
    let taken = first_known(None, Some(second));
    let absent = first_known::<u64>(None, None);
    assert(kept == Some(first) && taken == Some(second) && absent is None); // checks first_known_rule with check_first_known in agent_output_telemetry::the_first_known_time_is_kept
}

fn check_published_confirmation(at: u64) {
    let closed = published_confirmation(true, Some(at));
    let open = published_confirmation(false, Some(at));
    assert(closed == Some(at) && open is None); // checks published_confirmation_rule with check_published_confirmation in agent_output_telemetry::a_confirmation_time_needs_a_closed_turn
}

fn check_observed_update(observer: u64, identity: u8) {
    let both = observed_update(Some(observer), Some(identity));
    let foreign = observed_update(Some(observer), None::<u8>);
    let unobserved = observed_update(None::<u64>, Some(identity));
    assert(both == Some((observer, identity)) && foreign is None && unobserved is None); // checks observed_update_rule with check_observed_update in agent_output_telemetry::an_observation_needs_an_observer_and_an_identity
}

fn check_closing_entry(events: &[LogEvent], turn: u64, later: u64)
    requires
        events@.len() == 3,
        events@[0] == LogEvent::Stopped,
        events@[1] == LogEvent::TurnFailed(turn),
        events@[2] == LogEvent::TurnCompleted(later),
{
    let closed = closing_entry(true, events);
    let open = closing_entry(false, events);
    proof {
        assert(ended_turn(events@[0]) is None);
        assert(ended_turn(events@[1]) == Some(turn));
    }
    assert(closed == Some((1usize, turn)) && open is None); // checks closing_entry_rule with check_closing_entry in agent_output_telemetry::the_first_event_that_ends_the_turn_closes_it
}

}
