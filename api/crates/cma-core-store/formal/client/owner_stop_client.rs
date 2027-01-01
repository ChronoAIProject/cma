use cma_core_store::{agent_control_attempt::rules::Completion, agent_worker_transaction::owner_stop::rules::*, sandbox_transactions::stop_settlement::StopWriteOverflow};
use cma_kit_mongo::guarded::{FenceCheck, PreemptionOutcome, TransitionOutcome};
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::{AgentStatus, WorktreeStatus}};
use vstd::prelude::*;

verus! {

fn an_interrupted_turn_needs_its_stop() {
    let settle = stop_budget(true, true, || -> (r: bool) ensures r { true });
    let silent = stop_budget(true, true, || -> (r: bool) ensures !r { false });
    let alone = stop_budget(true, false, || -> (r: bool) ensures r { true });
    let other = stop_budget(false, false, || -> (r: bool) ensures !r { false });
    assert(settle is Settle && silent is Refused && alone is Refused && other is Unchanged); // checks stop_budget_rule with owner_stop_client::an_interrupted_turn_needs_its_stop in owner_stop::an_interrupted_turn_needs_its_parents_and_the_reply_of_its_stop
}

fn only_an_acknowledged_stop_is_settled() {
    proof { reveal_strlit("owner"); reveal_strlit("binding_retired"); reveal_strlit("operator"); }
    let reasons = StopReasons { owner: "owner", binding_retired: "binding_retired" };
    let exact = StopRequest {
        reason: Some("owner"), operation: MajorOpKind::StopAgent, phase: OpExecPhase::Executing,
        status: AgentStatus::Stopping, active_turn: None, authorized: true,
    };
    let owner = stop_settles(exact, reasons, true, Some(1));
    let retired = stop_settles(StopRequest { reason: Some("binding_retired"), ..exact }, reasons, true, Some(1));
    let operator = stop_settles(StopRequest { reason: Some("operator"), ..exact }, reasons, true, Some(1));
    let unasked = stop_settles(StopRequest { reason: None, ..exact }, reasons, true, Some(1));
    let restart = stop_settles(StopRequest { operation: MajorOpKind::RestartAgent, ..exact }, reasons, true, Some(1));
    let fencing = stop_settles(StopRequest { phase: OpExecPhase::FencingRollback, ..exact }, reasons, true, Some(1));
    let stopped = stop_settles(StopRequest { status: AgentStatus::Stopped, ..exact }, reasons, true, Some(1));
    let working = stop_settles(StopRequest { active_turn: Some(1), ..exact }, reasons, true, Some(1));
    let foreign = stop_settles(StopRequest { authorized: false, ..exact }, reasons, true, Some(1));
    let unanswered = stop_settles(exact, reasons, false, Some(1));
    let undated = stop_settles(exact, reasons, true, None);
    assert(owner && retired && !operator && !unasked && !restart && !fencing && !stopped && !working && !foreign && !unanswered && !undated); // checks owner_stop_request_rule with owner_stop_client::only_an_acknowledged_stop_is_settled in owner_stop::only_an_acknowledged_stop_is_settled
}

fn another_fence_has_its_own_answer() {
    let current = stop_fence(FenceCheck::Current);
    let stale = stop_fence(FenceCheck::StaleFence);
    let missing = stop_fence(FenceCheck::Superseded);
    assert(current is None && stale == Some(TransitionOutcome::StaleFence) && missing == Some(TransitionOutcome::Superseded)); // checks owner_stop_fence_rule with owner_stop_client::another_fence_has_its_own_answer in owner_stop::each_answer_of_a_step_has_its_own_meaning
}

fn a_changed_lineage_no_longer_answers() {
    let seen = ParentRevisions { sandbox: 1, workspace: 2, worktree: 3 };
    let kept = stop_parents_kept(true, seen, seen, || -> (r: bool) ensures r { true });
    let runtime = stop_parents_kept(true, seen, seen, || -> (r: bool) ensures !r { false });
    let agent = stop_parents_kept(false, seen, seen, || -> (r: bool) ensures r { true });
    let sandbox = stop_parents_kept(true, ParentRevisions { sandbox: 2, ..seen }, seen, || -> (r: bool) ensures r { true });
    let workspace = stop_parents_kept(true, ParentRevisions { workspace: 3, ..seen }, seen, || -> (r: bool) ensures r { true });
    let worktree = stop_parents_kept(true, ParentRevisions { worktree: 4, ..seen }, seen, || -> (r: bool) ensures r { true });
    assert(kept && !runtime && !agent && !sandbox && !workspace && !worktree); // checks owner_stop_parents_rule with owner_stop_client::a_changed_lineage_no_longer_answers in owner_stop::a_lineage_that_no_longer_answers_is_not_written
}

fn a_stop_takes_the_next_numbers() {
    let next = stop_numbers(5, 2);
    let revision = stop_numbers(u64::MAX, 2);
    let both = stop_numbers(u64::MAX, u64::MAX);
    let log = stop_numbers(5, u64::MAX);
    assert(next == (StopNumbers::Next { revision: 6, entry: 3 }) && revision is RevisionFull && both is RevisionFull && log is LogFull); // checks owner_stop_numbers_rule with owner_stop_client::a_stop_takes_the_next_numbers in owner_stop::each_answer_of_a_step_has_its_own_meaning
}

fn only_a_conversation_of_its_owner_keeps_the_reply() {
    proof { reveal_strlit("owner"); reveal_strlit("binding_retired"); }
    let kept = keeps_stop_reply(Some("conversation"), "owner", "owner");
    let retired = keeps_stop_reply(Some("conversation"), "binding_retired", "owner");
    let empty = keeps_stop_reply(None, "owner", "owner");
    assert(kept && !retired && !empty); // checks owner_stop_reply_rule with owner_stop_client::only_a_conversation_of_its_owner_keeps_the_reply in owner_stop::a_stop_ends_its_agent_its_log_and_its_worktree_together
}

fn only_a_lost_row_supersedes_the_stop() {
    let written = stop_log(Ok::<Option<u8>, u16>(Some(1)), |e: &u16| -> (r: bool) ensures r == (*e == 1) { *e == 1 });
    let missing = stop_log(Ok::<Option<u8>, u16>(None), |e: &u16| -> (r: bool) ensures r == (*e == 1) { *e == 1 });
    let lost = stop_log(Err::<Option<u8>, u16>(1), |e: &u16| -> (r: bool) ensures r == (*e == 1) { *e == 1 });
    let failed = stop_log(Err::<Option<u8>, u16>(2), |e: &u16| -> (r: bool) ensures r == (*e == 1) { *e == 1 });
    assert(written is Written && missing is Missing && lost is Superseded && failed == StopLog::Failed(2u16)); // checks owner_stop_log_rule with owner_stop_client::only_a_lost_row_supersedes_the_stop in owner_stop::each_answer_of_a_step_has_its_own_meaning
}

fn only_an_unfinished_worktree_fails() {
    let creating = stop_fails_worktree(WorktreeStatus::Creating);
    let ready = stop_fails_worktree(WorktreeStatus::Ready);
    let failed = stop_fails_worktree(WorktreeStatus::Failed);
    let removing = stop_fails_worktree(WorktreeStatus::Removing);
    let removed = stop_fails_worktree(WorktreeStatus::Removed);
    assert(creating && !ready && !failed && !removing && !removed); // checks stopped_worktree_rule with owner_stop_client::only_an_unfinished_worktree_fails in owner_stop::only_an_unfinished_worktree_fails_with_its_stop
}

fn only_an_applied_write_fails_the_worktree() {
    let applied = worktree_failed(PreemptionOutcome::Applied { fence: 1 });
    let taken = worktree_failed(PreemptionOutcome::Superseded);
    let stale = worktree_failed(PreemptionOutcome::StaleFence);
    assert(applied && !taken && !stale); // checks stopped_worktree_write_rule with owner_stop_client::only_an_applied_write_fails_the_worktree in owner_stop::each_answer_of_a_step_has_its_own_meaning
}

fn an_unknown_commit_is_read_at_its_own_time() {
    let unchanged = stop_end(Completion::<TransitionOutcome, u8, u16, u32>::Unchanged(TransitionOutcome::StaleFence));
    let committed = stop_end(Completion::<TransitionOutcome, u8, u16, u32>::Committed(1));
    let read = stop_end(Completion::<TransitionOutcome, u8, u16, u32>::Unknown { write: 1, error: 2, operation_time: Some(3) });
    let unread = stop_end(Completion::<TransitionOutcome, u8, u16, u32>::Unknown { write: 1, error: 2, operation_time: None });
    assert(unchanged == StopEnd::<u8, u16, u32>::Answer(TransitionOutcome::StaleFence) && committed == StopEnd::<u8, u16, u32>::Answer(TransitionOutcome::Applied) && read == (StopEnd::<u8, u16, u32>::ReadBack { write: 1, at: 3 }) && unread == StopEnd::<u8, u16, u32>::Unconfirmed(2)); // checks owner_stop_end_rule with owner_stop_client::an_unknown_commit_is_read_at_its_own_time in owner_stop::an_unknown_commit_is_applied_only_with_its_stopped_agent
}

fn a_full_number_is_named() {
    let revision = stop_overflow_field(StopWriteOverflow::Revision);
    let origin = stop_overflow_field(StopWriteOverflow::OriginFence);
    assert(revision@ == "owner Stop revision"@ && origin@ == "originating Stop fence"@); // checks owner_stop_overflow_rule with owner_stop_client::a_full_number_is_named in owner_stop::a_number_beyond_the_stored_one_is_named
}

/// The same inputs have one answer.
proof fn stop_budget_has_one_answer<F: FnOnce() -> bool>(
    interrupts: bool, parents: bool, receipt: F, one: StopBudget, other: StopBudget,
)
    requires
        receipt.requires(()), forall |yes: bool| !(#[trigger] receipt.ensures((), yes) && receipt.ensures((), !yes)),
        stop_budget_rule(interrupts, parents, receipt, one),
        stop_budget_rule(interrupts, parents, receipt, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn stop_parents_kept_has_one_answer<F: FnOnce() -> bool>(
    same_agent: bool, current: ParentRevisions, observed: ParentRevisions, runtime: F, one: bool, other: bool,
)
    requires
        runtime.requires(()), forall |yes: bool| !(#[trigger] runtime.ensures((), yes) && runtime.ensures((), !yes)),
        owner_stop_parents_rule(same_agent, current, observed, runtime, one),
        owner_stop_parents_rule(same_agent, current, observed, runtime, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn stop_log_has_one_answer<T, E, F: Fn(&E) -> bool>(
    recorded: Result<Option<T>, E>, lost_row: F, one: StopLog<E>, other: StopLog<E>,
)
    requires
        forall |error: &E| lost_row.requires((error,)),
        recorded matches Err(error) ==> (forall |yes: bool| !(#[trigger] lost_row.ensures((&error,), yes) && lost_row.ensures((&error,), !yes))),
        owner_stop_log_rule(recorded, lost_row, one),
        owner_stop_log_rule(recorded, lost_row, other),
    ensures
        one == other,
{
}

}
