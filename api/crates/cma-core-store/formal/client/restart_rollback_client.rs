use cma_core_store::{
    agent_control_attempt::rules::Completion,
    agent_control_transaction::restart_rollback::rules::*,
    agent_stop_evidence::rules::StopReply,
    sandbox_transactions::stop_settlement::StopEffect,
};
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::AgentStatus};
use vstd::prelude::*;

verus! {

fn only_a_running_restart_is_reserved() {
    let restart = MajorOpKind::RestartAgent;
    let deadline = reservation_plan(restart, OpExecPhase::Executing, Some(RollbackCause::Deadline));
    let refused = reservation_plan(restart, OpExecPhase::Executing, Some(RollbackCause::EffectRefused));
    let repeated = reservation_plan(restart, OpExecPhase::FencingRollback, None);
    let unnamed = reservation_plan(restart, OpExecPhase::Executing, None);
    let named = reservation_plan(restart, OpExecPhase::FencingRollback, Some(RollbackCause::Deadline));
    let creation = reservation_plan(restart, OpExecPhase::Executing, Some(RollbackCause::CreateCredentialExpiry));
    let stop = reservation_plan(MajorOpKind::StopAgent, OpExecPhase::Executing, Some(RollbackCause::Deadline));
    assert(deadline == Some(ReservationPlan { guard: ReservationGuard::PastCutoff, extends: true }) && refused == Some(ReservationPlan { guard: ReservationGuard::LiveLease, extends: true }) && repeated == Some(ReservationPlan { guard: ReservationGuard::LiveLease, extends: false }) && unnamed is None && named is None && creation is None && stop is None); // checks restart_rollback_plan_rule with restart_rollback_client::only_a_running_restart_is_reserved in restart_rollback::only_a_running_restart_is_reserved
}

fn a_stop_takes_the_next_fence() {
    let next = stop_authority(9);
    let full = stop_authority(u64::MAX);
    assert(next == Some(10u64) && full is None); // checks restart_rollback_fence_rule with restart_rollback_client::a_stop_takes_the_next_fence in restart_rollback::each_step_of_a_rollback_has_its_own_answer
}

fn a_reservation_never_shortens_the_lease() {
    let longer = reserved_until(100, 30, 129);
    let held = reserved_until(100, 30, 131);
    let bounded = reserved_until(i64::MAX, 30, 0);
    assert(longer == 130 && held == 131 && bounded == i64::MAX); // checks restart_rollback_until_rule with restart_rollback_client::a_reservation_never_shortens_the_lease in restart_rollback::each_step_of_a_rollback_has_its_own_answer
}

fn only_a_written_reservation_gives_the_lease_back() {
    let applied = reserved_lease(TransitionOutcome::Applied, 7u8);
    let stale = reserved_lease(TransitionOutcome::StaleFence, 7u8);
    let taken = reserved_lease(TransitionOutcome::Superseded, 7u8);
    assert(applied == Some(7u8) && stale is None && taken is None); // checks restart_rollback_lease_rule with restart_rollback_client::only_a_written_reservation_gives_the_lease_back in restart_rollback::each_step_of_a_rollback_has_its_own_answer
}

fn only_a_dated_reply_ends_a_reserved_rollback() {
    let (restart, fencing) = (MajorOpKind::RestartAgent, OpExecPhase::FencingRollback);
    let admitted = rollback_reply(restart, fencing, Some(1), Some(7u8));
    let silent = rollback_reply(restart, fencing, Some(1), None::<u8>);
    let undated = rollback_reply(restart, fencing, None, Some(7u8));
    let executing = rollback_reply(restart, OpExecPhase::Executing, Some(1), Some(7u8));
    let stop = rollback_reply(MajorOpKind::StopAgent, fencing, Some(1), Some(7u8));
    assert(admitted == Some(7u8) && silent is None && undated is None && executing is None && stop is None); // checks restart_rollback_reply_rule with restart_rollback_client::only_a_dated_reply_ends_a_reserved_rollback in restart_rollback::only_the_reply_to_a_reserved_rollback_is_settled
}

fn only_the_reserved_stop_on_the_same_runtime_ends_the_restart() {
    proof {
        reveal_strlit("operation"); reveal_strlit("effect"); reveal_strlit("agent"); reveal_strlit("workspace");
        reveal_strlit("conversation"); reveal_strlit("sandbox"); reveal_strlit("boot"); reveal_strlit("home"); reveal_strlit("other");
    }
    let rollback = RolledBack {
        operation: "operation", effect: "effect", agent: "agent", workspace: "workspace",
        conversation: Some("conversation"), origin: 8, fence: 9, stored_fence: 9, stored_authority: 10,
    };
    let reserved = StoredReservation { operation: Some("operation"), effect: Some("effect"), fence: Some(9), authority: Some(10) };
    let source = RestartedFrom {
        operation: "operation", sandbox: "sandbox", generation: 12, boot: "boot", home: "home",
        worktree_revision: 1, conversation: "conversation",
    };
    let effect = StopEffect {
        sandbox: "sandbox", workspace: Some("workspace"), origin_fence: 8, authority_fence: 10,
        effect: "effect", slot: "agent", live_processes: 0,
    };
    let reply = StopReply { effect, generation: 12, boot: "boot", home: "home" };
    let stopped = rollback_stopped(&rollback, &reserved, &source, &reply, 1, || -> (r: bool) ensures r { true });
    let moved = rollback_stopped(&rollback, &reserved, &source, &reply, 1, || -> (r: bool) ensures !r { false });
    let worktree = rollback_stopped(&rollback, &reserved, &source, &reply, 2, || -> (r: bool) ensures r { true });
    let unreserved = rollback_stopped(&rollback, &StoredReservation { operation: None, ..reserved }, &source, &reply, 1, || -> (r: bool) ensures r { true });
    let unnamed = rollback_stopped(&rollback, &StoredReservation { effect: Some("other"), ..reserved }, &source, &reply, 1, || -> (r: bool) ensures r { true });
    let fence = rollback_stopped(&rollback, &StoredReservation { fence: None, ..reserved }, &source, &reply, 1, || -> (r: bool) ensures r { true });
    let authority = rollback_stopped(&rollback, &StoredReservation { authority: Some(11), ..reserved }, &source, &reply, 1, || -> (r: bool) ensures r { true });
    let accepted = rollback_stopped(&rollback, &reserved, &RestartedFrom { operation: "other", ..source }, &reply, 1, || -> (r: bool) ensures r { true });
    let talk = rollback_stopped(&rollback, &reserved, &RestartedFrom { conversation: "other", ..source }, &reply, 1, || -> (r: bool) ensures r { true });
    let sandbox = rollback_stopped(&rollback, &reserved, &RestartedFrom { sandbox: "other", ..source }, &reply, 1, || -> (r: bool) ensures r { true });
    let equal = rollback_stopped(&rollback, &reserved, &source, &StopReply { effect: StopEffect { authority_fence: 9, ..effect }, ..reply }, 1, || -> (r: bool) ensures r { true });
    let live = rollback_stopped(&rollback, &reserved, &source, &StopReply { effect: StopEffect { live_processes: 1, ..effect }, ..reply }, 1, || -> (r: bool) ensures r { true });
    let slot = rollback_stopped(&rollback, &reserved, &source, &StopReply { effect: StopEffect { slot: "other", ..effect }, ..reply }, 1, || -> (r: bool) ensures r { true });
    let foreign = rollback_stopped(&rollback, &reserved, &source, &StopReply { effect: StopEffect { effect: "other", ..effect }, ..reply }, 1, || -> (r: bool) ensures r { true });
    let origin = rollback_stopped(&rollback, &reserved, &source, &StopReply { effect: StopEffect { origin_fence: 7, ..effect }, ..reply }, 1, || -> (r: bool) ensures r { true });
    let workspace = rollback_stopped(&rollback, &reserved, &source, &StopReply { effect: StopEffect { workspace: None, ..effect }, ..reply }, 1, || -> (r: bool) ensures r { true });
    let generation = rollback_stopped(&rollback, &reserved, &source, &StopReply { generation: 13, ..reply }, 1, || -> (r: bool) ensures r { true });
    let boot = rollback_stopped(&rollback, &reserved, &source, &StopReply { boot: "other", ..reply }, 1, || -> (r: bool) ensures r { true });
    let home = rollback_stopped(&rollback, &reserved, &source, &StopReply { home: "other", ..reply }, 1, || -> (r: bool) ensures r { true });
    assert(stopped && !moved && !worktree && !unreserved && !unnamed && !fence && !authority && !accepted && !talk && !sandbox && !equal && !live && !slot && !foreign && !origin && !workspace && !generation && !boot && !home); // checks restart_rollback_stop_rule with restart_rollback_client::only_the_reserved_stop_on_the_same_runtime_ends_the_restart in restart_rollback::a_rollback_that_no_longer_answers_is_not_written
}

fn only_an_unknown_commit_is_read_back() {
    let committed = rollback_end(Completion::<TransitionOutcome, u8, u16, u32>::Committed(7));
    let stale = rollback_end(Completion::<TransitionOutcome, u8, u16, u32>::Unchanged(TransitionOutcome::StaleFence));
    let unknown = rollback_end(Completion::<TransitionOutcome, u8, u16, u32>::Unknown { write: 7, error: 1, operation_time: None });
    assert(committed == RollbackEnd::<u8>::Answer(TransitionOutcome::Applied) && stale == RollbackEnd::<u8>::Answer(TransitionOutcome::StaleFence) && unknown == RollbackEnd::ReadBack(7u8)); // checks restart_rollback_end_rule with restart_rollback_client::only_an_unknown_commit_is_read_back in restart_rollback::an_unknown_rollback_is_applied_only_with_its_proofs
}

fn only_a_delete_of_a_restart_keeps_the_stop() {
    let kept = keeps_closed_stop(AgentStatus::Restarting, AgentStatus::Deleting);
    let stopping = keeps_closed_stop(AgentStatus::Restarting, AgentStatus::Stopping);
    let ready = keeps_closed_stop(AgentStatus::Ready, AgentStatus::Deleting);
    assert(kept && !stopping && !ready); // checks closed_stop_kept_rule with restart_rollback_client::only_a_delete_of_a_restart_keeps_the_stop in restart_rollback::a_delete_keeps_the_stop_before_its_restart
}

fn only_the_time_of_the_consumed_stop_is_kept() {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let kept = closed_stop_time("one", "one");
    let other = closed_stop_time("one", "two");
    assert(kept is Some && kept->0@ == "one"@ && other is None); // checks closed_stop_time_rule with restart_rollback_client::only_the_time_of_the_consumed_stop_is_kept in restart_rollback::each_step_of_a_rollback_has_its_own_answer
}

/// The same inputs have one answer.
proof fn rollback_stopped_has_one_answer<F: FnOnce() -> bool>(
    rollback: &RolledBack<'_>, reserved: &StoredReservation<'_>, source: &RestartedFrom<'_>, reply: &StopReply<'_>, worktree_revision: u64, runtime: F, one: bool, other: bool,
)
    requires
        runtime.requires(()), forall |yes: bool| !(#[trigger] runtime.ensures((), yes) && runtime.ensures((), !yes)),
        restart_rollback_stop_rule(rollback, reserved, source, reply, worktree_revision, runtime, one),
        restart_rollback_stop_rule(rollback, reserved, source, reply, worktree_revision, runtime, other),
    ensures
        one == other,
{
}

fn a_rollback_waits_for_its_own_time() {
    let live = guard_terms(ReservationGuard::LiveLease, 4);
    let cutoff = guard_terms(ReservationGuard::PastCutoff, 4);
    assert(rollback_permitted(live, 11, 90, 10) && !rollback_permitted(live, 10, 10, 10) && rollback_permitted(cutoff, 11, 14, 10) && rollback_permitted(cutoff, 9, 9, 10) && !rollback_permitted(cutoff, 10, 11, 10) && !rollback_permitted(cutoff, 11, 15, 10)); // checks rollback_guard_rule with restart_rollback_client::a_rollback_waits_for_its_own_time in restart_rollback::a_rollback_is_reserved_under_its_own_time_conditions
}

}
