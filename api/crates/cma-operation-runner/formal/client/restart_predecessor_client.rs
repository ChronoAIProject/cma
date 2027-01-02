use cma_operation_runner::fenced_timeout::{
    control_helper_rules::{comparison_equal, control_comparison}, restart_predecessor_rules::*,
};
use vstd::prelude::*;

verus! {

pub fn check_restart_predecessor() {
    let conversation = "conversation";
    let agent = "agent";
    let operation = "stop";
    let time = "the original time";
    let evidence = &9u8;
    let accepted = AcceptedStopPredecessor {
        revision: 20, conversation, generation: 5, incarnation: 7,
        agent, operation, evidence_agent: agent,
        evidence_operation: operation, evidence,
    };
    let saved = SavedStopPredecessor {
        revision: 20, conversation, generation: 5,
        closed_incarnation: 6, restart_incarnation: 7, close_operation: None,
        close_digest: None, evidence: Some(evidence), command_operation: Some(operation),
        stopped_at: Some(time),
    };
    let same = |evidence: &u8, expected: &u8| -> (same: bool)
        ensures same == (*evidence == *expected) { *evidence == *expected };
    let disordered = PredecessorTimes { stopped: Some(7), completed: Some(8), accepted: Some(9) };
    let refused = restart_predecessor(&accepted, Some(&saved), Some(disordered), same);
    assert(refused is Refuse); // checks restart_predecessor_rule with restart_predecessor_client::check_restart_predecessor in fenced_timeout::restart_predecessor::requires_exact_stop_and_ordered_timestamps

    let same = |evidence: &u8, expected: &u8| -> (same: bool)
        ensures same == (*evidence == *expected) { *evidence == *expected };
    assert(same.ensures((evidence, evidence), true));
    assert(comparison_equal((evidence, evidence), same));
    let read = restart_predecessor(&accepted, Some(&saved), None, same);
    assert(read matches RestartPredecessorStep::ReadTimes(at) && at == time);

    let same = |evidence: &u8, expected: &u8| -> (same: bool)
        ensures same == (*evidence == *expected) { *evidence == *expected };
    assert(same.ensures((evidence, evidence), true));
    assert(comparison_equal((evidence, evidence), same));
    let equal = PredecessorTimes { stopped: Some(7), completed: Some(7), accepted: Some(7) };
    let confirmed = restart_predecessor(&accepted, Some(&saved), Some(equal), same);
    assert(confirmed is Confirmed);
}

proof fn restart_predecessor_has_one_answer<'a, E, F: FnOnce(&'a E, &'a E) -> bool>(
    accepted: &AcceptedStopPredecessor<'a, E>, saved: Option<&SavedStopPredecessor<'a, E>>,
    times: Option<PredecessorTimes>, same: F, one: RestartPredecessorStep<'a>, other: RestartPredecessorStep<'a>,
)
    requires
        saved matches Some(record)
            ==> (record.evidence matches Some(evidence)
                ==> control_comparison((evidence, accepted.evidence), same)),
        restart_predecessor_rule(accepted, saved, times, same, one),
        restart_predecessor_rule(accepted, saved, times, same, other),
    ensures one == other,
{}

}
