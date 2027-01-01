use cma_core_store::sandbox_storage::inactivity_certification::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_certification_action() {
    let waiting = certification_action(Evidence::<u64>::Missing, Progress::Preparing);
    let ready = certification_action(Evidence::Latest(7u64), Progress::Missing);
    let missing = certification_action(Evidence::<u64>::Missing, Progress::Complete);
    let cap = certification_action(Evidence::<u64>::ByteLimit, Progress::Preparing);
    let total = certification_action(Evidence::<u64>::AggregateBytes, Progress::Complete);
    let ghost exact = waiting == CertificationAction::Defer(Progress::Preparing)
        && ready == CertificationAction::Head(7)
        && missing == CertificationAction::Defer(Progress::Missing)
        && cap is ByteLimit && total is AggregateBytes;
    assert(exact); // checks certification_action_rule with inactivity_certification_client::check_certification_action in inactivity_certification::pending_evidence_survives_missing_until_a_byte_refusal
}

pub fn check_certification_progress() {
    let none: &[Progress] = &[];
    let one: &[Progress] = &[Progress::Missing];
    let proved: &[Progress] = &[Progress::Complete, Progress::Complete, Progress::Complete];
    let first: &[Progress] = &[Progress::Missing, Progress::Complete, Progress::Complete];
    let last: &[Progress] = &[Progress::Complete, Progress::Complete, Progress::Missing];
    let waits: &[Progress] = &[Progress::Complete, Progress::Preparing, Progress::Missing];
    let (empty, single, all) = (certification_progress(none), certification_progress(one), certification_progress(proved));
    let (leading, busy, pending) = (certification_progress(first), certification_progress(last), certification_progress(waits));
    assert(one@[0] is Missing && first@[0] is Missing && last@[2] is Missing && waits@[1] is Preparing);
    assert(empty is Complete && single is Missing && all is Complete && leading is Missing && busy is Missing && pending is Preparing); // checks certification_progress_rule with inactivity_certification_client::check_certification_progress in inactivity_certification::one_busy_agent_at_any_place_prevents_the_pause
}

pub fn check_next_certification_agent() {
    let first = next_certification_agent::<u64>(None, QuietAgent {
        status: "ready", work_settled: true, worker_lease: false, stop_requested: false,
        active_turn: false, queued_messages: 0, head: 1,
    });
    let taken = next_certification_agent(Some(&7u64), QuietAgent {
        status: "paused", work_settled: true, worker_lease: false, stop_requested: false,
        active_turn: false, queued_messages: 0, head: 1,
    });
    let busy = next_certification_agent::<u64>(None, QuietAgent {
        status: "ready", work_settled: true, worker_lease: false, stop_requested: false,
        active_turn: false, queued_messages: 1, head: 1,
    });
    assert(first && !taken && !busy); // checks next_certification_agent_rule with inactivity_certification_client::check_next_certification_agent in inactivity_certification::selects_the_first_quiet_nonempty_legacy_agent
}

pub fn check_certification_completion(budget: u64) {
    let complete = certification_completion(Progress::Complete, budget);
    let pending = certification_completion(Progress::Preparing, 7u64);
    let missing = certification_completion(Progress::Missing, budget);
    let example = certification_completion(Progress::Missing, 7u64);
    assert(complete is Certified && pending is Pending && missing == Completion::Missing(budget) && example == Completion::Missing(7)); // checks certification_completion_rule with inactivity_certification_client::check_certification_completion in inactivity_certification::completion_keeps_the_original_budget_reason
}

pub fn check_preparation_label() {
    let timeout = preparation_label(PreparationOutcome::Timeout);
    let refused = preparation_label(PreparationOutcome::Refused);
    let progress = preparation_label(PreparationOutcome::Progress);
    let certified = preparation_label(PreparationOutcome::Certified);
    let bytes = preparation_label(PreparationOutcome::ByteLimit);
    assert(timeout@ == "timeout"@ && refused@ == "refused"@ && progress@ == "progress"@ && certified@ == "certified"@ && bytes@ == "byte_limit"@); // checks preparation_label_rule with inactivity_certification_client::check_preparation_label in inactivity_certification::preserves_the_original_preparation_labels
}

}
