use cma_core_store::agent_control_attempt::rules::*;
use vstd::prelude::*;

verus! {

type End = Attempt<u8, u16, u32, u64, i64>;
type Failure = BodyError<u32, u64>;
type Step = BodyStep<u8, u16, u32, u64>;
type Follow = Next<u8, u16, u32, u64, i64>;

fn conflict(code: &u64) -> (result: bool)
    ensures result == (*code == 112),
{
    *code == 112
}

fn unavailable(code: u64) -> (result: u32)
    ensures result == 1,
{
    1
}

fn fence_refused(code: u64) -> (result: u32)
    ensures result == 2,
{
    2
}

fn each_stage_has_its_label() {
    let dispatch = stage_label(Stage::RestartDispatch);
    let ready = stage_label(Stage::RestartReady);
    let reserve = stage_label(Stage::RestartRollbackReserve);
    let settle = stage_label(Stage::RestartRollbackSettle);
    let delete = stage_label(Stage::Delete);
    let stop = stage_label(Stage::OwnerStop);
    assert(dispatch@ == "restart_dispatch"@ && ready@ == "restart_ready"@ && reserve@ == "restart_rollback_reserve"@ && settle@ == "restart_rollback_settle"@ && delete@ == "delete_settle"@ && stop@ == "owner_stop_settle"@); // checks control_stage_label_rule with control_attempt_client::each_stage_has_its_label in control_attempt::each_stage_has_its_label_and_its_time
}

fn only_a_forward_restart_keeps_the_deadline() {
    let dispatch = stage_limit(Stage::RestartDispatch, 200, 100);
    let ready = stage_limit(Stage::RestartReady, 100, 200);
    let reserve = stage_limit(Stage::RestartRollbackReserve, 200, 100);
    let settle = stage_limit(Stage::RestartRollbackSettle, 200, 100);
    let delete = stage_limit(Stage::Delete, 200, 100);
    let stop = stage_limit(Stage::OwnerStop, 200, 100);
    assert(dispatch == 100 && ready == 100 && reserve == 200 && settle == 200 && delete == 200 && stop == 200); // checks control_stage_limit_rule with control_attempt_client::only_a_forward_restart_keeps_the_deadline in control_attempt::each_stage_has_its_label_and_its_time
}

fn a_stage_never_outlives_its_limit() {
    let left = stage_time(150, 100, 500);
    let longest = stage_time(10_000, 100, 500);
    let over = stage_time(100, 150, 500);
    let exact = stage_time(100, 100, 500);
    let far = stage_time(i64::MAX, i64::MIN, u64::MAX);
    assert(left == 50 && longest == 500 && over == 0 && exact == 0 && far == i64::MAX); // checks control_stage_time_rule with control_attempt_client::a_stage_never_outlives_its_limit in control_attempt::each_stage_has_its_label_and_its_time
}

fn only_the_owner_of_this_agent_starts() {
    let own = authority_accepted(true, Some("agent"), "agent");
    let other = authority_accepted(true, Some("agents"), "agent");
    let missing = authority_accepted(true, None, "agent");
    let single = authority_accepted(false, None, "agent");
    proof {
        reveal_strlit("agent"); reveal_strlit("agents"); assert("agent"@.len() != "agents"@.len());
    }
    assert(own && !other && !missing && single); // checks control_authority_rule with control_attempt_client::only_the_owner_of_this_agent_starts in control_attempt::a_control_starts_only_for_its_own_agent
}

fn a_domain_refusal_has_no_driver_error() {
    let refusal = Failure::Domain(7);
    let write = Failure::Driver(9);
    let fence = Failure::Fence(11);
    let none = driver_error(&refusal);
    let driver = driver_error(&write);
    let fenced = driver_error(&fence);
    assert(none is None && driver is Some && *driver->0 == 9 && fenced is Some && *fenced->0 == 11); // checks control_driver_error_rule with control_attempt_client::a_domain_refusal_has_no_driver_error in control_attempt::only_a_write_conflict_runs_again
}

fn only_a_write_conflict_repeats() {
    let write = attempt_repeats(&Failure::Driver(112), conflict);
    let fence = attempt_repeats(&Failure::Fence(112), conflict);
    let other = attempt_repeats(&Failure::Driver(9), conflict);
    let refusal = attempt_repeats(&Failure::Domain(112), conflict);
    assert(write && fence && !other && !refusal); // checks control_repeats_rule with control_attempt_client::only_a_write_conflict_repeats in control_attempt::only_a_write_conflict_runs_again
}

fn each_error_is_reported_by_its_own_function() {
    let refusal = reported_error(Failure::Domain(7), unavailable, fence_refused);
    let write = reported_error(Failure::Driver(9), unavailable, fence_refused);
    let fence = reported_error(Failure::Fence(9), unavailable, fence_refused);
    assert(refusal == 7 && write == 1 && fence == 2); // checks control_reported_rule with control_attempt_client::each_error_is_reported_by_its_own_function in control_attempt::only_a_write_conflict_runs_again
}

fn a_failed_start_needs_a_confirmed_end() {
    let again: End = failed_start(Failure::Fence(9), true);
    let unknown: End = failed_start(Failure::Fence(9), false);
    assert(again == End::Retry(Failure::Fence(9)) && unknown == End::UnconfirmedAbort(Failure::Fence(9))); // checks control_failed_start_rule with control_attempt_client::a_failed_start_needs_a_confirmed_end in control_attempt::only_a_write_conflict_runs_again
}

fn only_a_live_write_commits() {
    let commit: Step = body_step(Some(Ok(Body::Write(5))), true, 4);
    let late: Step = body_step(Some(Ok(Body::Write(5))), false, 4);
    let leave: Step = body_step(Some(Ok(Body::Unchanged(3))), false, 4);
    let error: Step = body_step(Some(Err(Failure::Driver(9))), false, 4);
    let silent: Step = body_step(None, false, 4);
    assert(commit == Step::Commit(5) && late == Step::Abort(Failure::Domain(4)) && leave == Step::Leave(3) && error == Step::Abort(Failure::Driver(9)) && silent == Step::Abort(Failure::Domain(4))); // checks control_body_step_rule with control_attempt_client::only_a_live_write_commits in control_attempt::only_a_live_control_commits_its_write
}

fn an_unchanged_result_needs_the_end() {
    let ended: End = unchanged_attempt(3, Some(Ok(())), 4);
    let refused: End = unchanged_attempt(3, Some(Err(9)), 4);
    let silent: End = unchanged_attempt(3, None, 4);
    assert(ended == End::Finished(Ok(Completion::Unchanged(3))) && refused == End::UnconfirmedAbort(Failure::Driver(9)) && silent == End::UnconfirmedAbort(Failure::Domain(4))); // checks control_unchanged_rule with control_attempt_client::an_unchanged_result_needs_the_end in control_attempt::only_a_live_control_commits_its_write
}

fn an_abort_repeats_only_a_confirmed_conflict() {
    let again: End = aborted_attempt(Failure::Fence(112), conflict, true);
    let failed: End = aborted_attempt(Failure::Driver(9), conflict, true);
    let refused: End = aborted_attempt(Failure::Domain(7), conflict, true);
    let unknown: End = aborted_attempt(Failure::Driver(112), conflict, false);
    assert(again == End::Retry(Failure::Fence(112)) && failed == End::Finished(Err(Failure::Driver(9))) && refused == End::Finished(Err(Failure::Domain(7))) && unknown == End::UnconfirmedAbort(Failure::Driver(112))); // checks control_aborted_rule with control_attempt_client::an_abort_repeats_only_a_confirmed_conflict in control_attempt::only_a_write_conflict_runs_again
}

fn a_commit_without_an_answer_keeps_its_write() {
    let done: End = committed_attempt(5, CommitReply::Committed, conflict, Some(6));
    let unknown: End = committed_attempt(5, CommitReply::Unknown(9), conflict, Some(6));
    let late: End = committed_attempt(5, CommitReply::Late(9), conflict, None);
    let again: End = committed_attempt(5, CommitReply::Retry(112), conflict, Some(6));
    let other: End = committed_attempt(5, CommitReply::Retry(9), conflict, Some(6));
    let failed: End = committed_attempt(5, CommitReply::Failed(112), conflict, Some(6));
    assert(done == End::Finished(Ok(Completion::Committed(5))) && unknown == End::Finished(Ok(Completion::Unknown { write: 5, error: 9, operation_time: Some(6) })) && late == End::UnconfirmedCommit(Completion::Unknown { write: 5, error: 9, operation_time: None }) && again == End::Retry(Failure::Driver(112)) && other == End::Finished(Err(Failure::Driver(9))) && failed == End::Finished(Err(Failure::Driver(112)))); // checks control_committed_rule with control_attempt_client::a_commit_without_an_answer_keeps_its_write in control_attempt::a_commit_without_an_answer_keeps_its_write
}

fn an_unconfirmed_end_keeps_its_place() {
    let done = attempt_settled(&End::Finished(Ok(Completion::Committed(5))));
    let again = attempt_settled(&End::Retry(Failure::Driver(112)));
    let abort = attempt_settled(&End::UnconfirmedAbort(Failure::Driver(9)));
    let commit = attempt_settled(&End::UnconfirmedCommit(Completion::Committed(5)));
    assert(done && again && !abort && !commit); // checks control_settled_rule with control_attempt_client::an_unconfirmed_end_keeps_its_place in control_attempt::every_end_has_its_label_and_its_next_step
}

fn every_end_has_its_label() {
    let committed = attempt_label(&End::Finished(Ok(Completion::Committed(5))));
    let readback = attempt_label(&End::Finished(Ok(Completion::Unknown { write: 5, error: 9, operation_time: None })));
    let unchanged = attempt_label(&End::Finished(Ok(Completion::Unchanged(3))));
    let failed = attempt_label(&End::Finished(Err(Failure::Domain(7))));
    let again = attempt_label(&End::Retry(Failure::Driver(112)));
    let abort = attempt_label(&End::UnconfirmedAbort(Failure::Driver(9)));
    let late = attempt_label(&End::UnconfirmedCommit(Completion::Committed(5)));
    assert(committed@ == "committed"@ && readback@ == "commit_readback"@ && unchanged@ == "unchanged"@ && failed@ == "failed"@ && again@ == "retry_write_conflict"@ && abort@ == "abort_unconfirmed"@ && late@ == "commit_timeout_readback"@); // checks control_attempt_label_rule with control_attempt_client::every_end_has_its_label in control_attempt::every_end_has_its_label_and_its_next_step
}

fn a_late_commit_names_no_driver_error() {
    let lost = End::Finished(Ok(Completion::Unknown { write: 5, error: 9, operation_time: None }));
    let failed = End::Finished(Err(Failure::Driver(10)));
    let again = End::Retry(Failure::Fence(112));
    let abort = End::UnconfirmedAbort(Failure::Domain(7));
    let late = End::UnconfirmedCommit(Completion::Unknown { write: 5, error: 9, operation_time: None });
    let done = End::Finished(Ok(Completion::Committed(5)));
    let (lost, failed, again) = (attempt_error(&lost), attempt_error(&failed), attempt_error(&again));
    let (abort, late, done) = (attempt_error(&abort), attempt_error(&late), attempt_error(&done));
    assert(lost is Some && *lost->0 == 9 && failed is Some && *failed->0 == 10 && again is Some && *again->0 == 112 && abort is None && late is None && done is None); // checks control_attempt_error_rule with control_attempt_client::a_late_commit_names_no_driver_error in control_attempt::every_end_has_its_label_and_its_next_step
}

fn only_a_confirmed_conflict_goes_again() {
    let done = attempt_next(End::Finished(Ok(Completion::Committed(5))));
    let failed = attempt_next(End::Finished(Err(Failure::Domain(7))));
    let again = attempt_next(End::Retry(Failure::Driver(112)));
    let abort = attempt_next(End::UnconfirmedAbort(Failure::Driver(112)));
    let late = attempt_next(End::UnconfirmedCommit(Completion::Committed(5)));
    assert(done == Follow::Return(Ok(Completion::Committed(5))) && failed == Follow::Return(Err(Failure::Domain(7))) && again == Follow::Again(Failure::Driver(112)) && abort == Follow::Return(Err(Failure::Driver(112))) && late == Follow::Return(Ok(Completion::Committed(5)))); // checks control_next_rule with control_attempt_client::only_a_confirmed_conflict_goes_again in control_attempt::every_end_has_its_label_and_its_next_step
}

fn the_last_conflict_is_reported() {
    let last = last_error(Some(Failure::Driver(112)), 4);
    let never = last_error::<u32, u64>(None, 4);
    assert(last == Failure::Driver(112) && never == Failure::Domain(4)); // checks control_last_error_rule with control_attempt_client::the_last_conflict_is_reported in control_attempt::every_end_has_its_label_and_its_next_step
}

/// The same inputs have one answer.
proof fn attempt_repeats_has_one_answer<D, E, F: Fn(&E) -> bool>(
    error: &BodyError<D, E>, conflict: F, one: bool, other: bool,
)
    requires
        control_conflict_known(*error, conflict),
        *error matches BodyError::Driver(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
        *error matches BodyError::Fence(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
        control_repeats_rule(*error, conflict, one),
        control_repeats_rule(*error, conflict, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn reported_error_has_one_answer<D, E, F: Fn(E) -> D, G: Fn(E) -> D>(
    error: BodyError<D, E>, driver: F, fence: G, one: D, other: D,
)
    requires
        error matches BodyError::Driver(source) ==> driver.requires((source,)),
        error matches BodyError::Fence(source) ==> fence.requires((source,)),
        error matches BodyError::Driver(source) ==> forall |one: D, two: D| driver.ensures((source,), one) && driver.ensures((source,), two) ==> one == two,
        error matches BodyError::Fence(source) ==> forall |one: D, two: D| fence.ensures((source,), one) && fence.ensures((source,), two) ==> one == two,
        control_reported_rule(error, driver, fence, one),
        control_reported_rule(error, driver, fence, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn aborted_attempt_has_one_answer<T, W, D, E, P, F: Fn(&E) -> bool>(
    error: BodyError<D, E>, conflict: F, confirmed: bool, one: Attempt<T, W, D, E, P>, other: Attempt<T, W, D, E, P>,
)
    requires
        control_conflict_known(error, conflict),
        error matches BodyError::Driver(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
        error matches BodyError::Fence(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
        control_aborted_rule(error, conflict, confirmed, one),
        control_aborted_rule(error, conflict, confirmed, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn committed_attempt_has_one_answer<T, W, D, E, P, F: Fn(&E) -> bool>(
    write: W, reply: CommitReply<E>, conflict: F, operation_time: Option<P>, one: Attempt<T, W, D, E, P>, other: Attempt<T, W, D, E, P>,
)
    requires
        reply matches CommitReply::Retry(source) ==> conflict.requires((&source,)),
        reply matches CommitReply::Retry(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
        control_committed_rule(write, reply, conflict, operation_time, one),
        control_committed_rule(write, reply, conflict, operation_time, other),
    ensures
        one == other,
{
}

}
