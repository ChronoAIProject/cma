use cma_core_store::agent_capacity_recovery::{
    commit_result::RecoveryCommit, receipt_read::ReceiptRequest, result_rules::{RecoveryIdentity, ResultPhase},
    worker::rules::*,
};
use vstd::prelude::*;

verus! {

fn a_claim_holds_the_original_request(agent: &str, other: &str, key: &str)
    requires agent@ != other@,
{
    let identity = RecoveryIdentity { agent, key, fingerprint: key };
    let request = ReceiptRequest { identity, failure_sequence: 7, requested_at: key };
    let exact = claim_matches(request, agent, request);
    let foreign = claim_matches(request, other, request);
    let moved = claim_matches(ReceiptRequest { failure_sequence: 8, ..request }, agent, request);
    assert(exact && !foreign && !moved); // checks claimed_request_rule with recovery_worker_client::a_claim_holds_the_original_request in recovery_worker::a_claim_for_another_agent_refuses_before_attachment
}

fn only_completed_work_attaches_again() {
    let completed = attaches_again(ResultPhase::Completed);
    let admitted = attaches_again(ResultPhase::Admitted);
    let attaching = attaches_again(ResultPhase::Attaching);
    let superseded = attaches_again(ResultPhase::Superseded);
    assert(completed && !admitted && !attaching && !superseded); // checks reattach_rule with recovery_worker_client::only_completed_work_attaches_again in recovery_worker::uncertain_claim_and_superseded_work_make_no_runtime_call
}

fn a_changed_activation_drops_the_attachment() {
    let same = activation_answer(&5u64, &5u64, 9u8, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let changed = activation_answer(&5u64, &6u64, 9u8, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    assert(same == ActivationAnswer::Current(9u8) && changed is Changed); // checks activation_answer_rule with recovery_worker_client::a_changed_activation_drops_the_attachment in recovery_worker::an_attachment_counts_only_while_the_activation_is_unchanged
}

fn only_an_unavailable_runtime_is_retried() {
    let attached = attach_step(Some(Ok::<u8, u64>(9)), |error: &u64| -> (r: bool) ensures r == (*error == 1) { *error == 1 });
    let late = attach_step(None::<Result<u8, u64>>, |error: &u64| -> (r: bool) ensures r == (*error == 1) { *error == 1 });
    let away = attach_step(Some(Err::<u8, u64>(1)), |error: &u64| -> (r: bool) ensures r == (*error == 1) { *error == 1 });
    let refused = attach_step(Some(Err::<u8, u64>(2)), |error: &u64| -> (r: bool) ensures r == (*error == 1) { *error == 1 });
    assert(attached == AttachStep::<u8, u64>::Confirm(9) && late is Retry && away is Retry && refused == AttachStep::<u8, u64>::Fail(2)); // checks attach_step_rule with recovery_worker_client::only_an_unavailable_runtime_is_retried in recovery_worker::unavailable_and_timeout_are_paced_without_input_or_activation
}

fn completion_follows_the_claim() {
    let first = completed_revision(4);
    let last = completed_revision(u64::MAX);
    assert(first == Some(5u64) && last is None); // checks completed_revision_rule with recovery_worker_client::completion_follows_the_claim in recovery_worker::the_last_revision_has_no_completion
}

fn only_the_exact_record_activates() {
    let recorded = completion_step(RecoveryCommit::Recorded(&5u64), false, &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let wrong = completion_step(RecoveryCommit::Recorded(&6u64), true, &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let unknown = completion_step(RecoveryCommit::Unknown, false, &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let again = completion_step(RecoveryCommit::Unknown, true, &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let aborted = completion_step(RecoveryCommit::KnownAbort, false, &5u64, |a: &u64, b: &u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    assert(recorded is Activate && wrong is Refuse && unknown is Reconcile && again is Report && aborted is Report); // checks completion_step_rule with recovery_worker_client::only_the_exact_record_activates in recovery_worker::uncertain_completion_reconciles_without_repeating_mutation_or_attachment
}

/// The same inputs have one answer.
proof fn activation_answer_has_one_answer<A, T, F: FnOnce(&A, &A) -> bool>(
    before: &A, after: &A, attached: T, same: F, one: ActivationAnswer<T>, other: ActivationAnswer<T>,
)
    requires
        same.requires((before, after)),
        forall |yes: bool| !(#[trigger] same.ensures((before, after), yes) && same.ensures((before, after), !yes)),
        activation_answer_rule(before, after, same, attached, one),
        activation_answer_rule(before, after, same, attached, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn attach_step_has_one_answer<T, E, F: FnOnce(&E) -> bool>(
    answer: Option<Result<T, E>>, unavailable: F, one: AttachStep<T, E>, other: AttachStep<T, E>,
)
    requires
        forall |error: &E| unavailable.requires((error,)),
        forall |error: &E, yes: bool| !(#[trigger] unavailable.ensures((error,), yes) && unavailable.ensures((error,), !yes)),
        attach_step_rule(answer, unavailable, one),
        attach_step_rule(answer, unavailable, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn completion_step_has_one_answer<W, F: FnOnce(&W, &W) -> bool>(
    outcome: RecoveryCommit<&W>, reconciled: bool, expected: &W, same: F, one: CompletionStep, other: CompletionStep,
)
    requires
        forall |recorded: &W| same.requires((recorded, expected)),
        forall |recorded: &W, yes: bool| !(#[trigger] same.ensures((recorded, expected), yes) && same.ensures((recorded, expected), !yes)),
        completion_step_rule(outcome, reconciled, expected, same, one),
        completion_step_rule(outcome, reconciled, expected, same, other),
    ensures
        one == other,
{
}

}
