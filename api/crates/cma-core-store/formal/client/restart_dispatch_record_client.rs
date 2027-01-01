use cma_core_store::agent_control_transaction::restart_dispatch::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};
use vstd::prelude::*;

verus! {

fn same(left: &u64, right: &u64) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn an_open_goes_only_to_a_live_restart_on_its_own_parents() {
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::RestartAgent, fence: 9, owner: "member", until_ms: 12_000, deadline_ms: 60_000, phase: OpExecPhase::Executing, origin: 8 };
    let times = DispatchTimes { updated: Some(11), dispatched: Some(11) };
    let parents = DispatchParents { sandbox: SandboxStatus::Active, operation: None::<&u64>, capture: None::<&u64>, delivered: true, workspace: WorkspaceStatus::Ready, worktree_revision: 3, source_revision: 3 };
    let permitted = dispatch_permitted(&lease, times, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let request = dispatch_permitted(&lease, times, &parents, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let options = dispatch_permitted(&lease, times, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let retained = dispatch_permitted(&lease, times, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    let qualified = dispatch_permitted(&lease, times, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let rollback = dispatch_permitted(&LeaseObservation { phase: OpExecPhase::FencingRollback, ..lease }, times, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let ended = dispatch_permitted(&LeaseObservation { until_ms: 11_000, ..lease }, times, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let overdue = dispatch_permitted(&LeaseObservation { deadline_ms: 11_000, ..lease }, times, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let early = dispatch_permitted(&lease, DispatchTimes { updated: Some(12), ..times }, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let unread = dispatch_permitted(&lease, DispatchTimes { dispatched: None, ..times }, &parents, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let paused = dispatch_permitted(&lease, times, &DispatchParents { sandbox: SandboxStatus::Paused, ..parents }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let operated = dispatch_permitted(&lease, times, &DispatchParents { operation: Some(&1u64), ..parents }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let captured = dispatch_permitted(&lease, times, &DispatchParents { capture: Some(&1u64), ..parents }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let keyless = dispatch_permitted(&lease, times, &DispatchParents { delivered: false, ..parents }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let removing = dispatch_permitted(&lease, times, &DispatchParents { workspace: WorkspaceStatus::Removing, ..parents }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let moved = dispatch_permitted(&lease, times, &DispatchParents { worktree_revision: 4, ..parents }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    assert(permitted && !request && !options && !retained && !qualified && !rollback && !ended && !overdue && !early && !unread && !paused && !operated && !captured && !keyless && !removing && !moved); // checks restart_dispatch_permit_rule with restart_dispatch_record_client::an_open_goes_only_to_a_live_restart_on_its_own_parents in restart_dispatch_record::an_open_is_permitted_only_to_a_live_restart_on_its_own_parents
}

fn one_open_is_recorded_once() {
    let first = dispatch_step(None, &7u64, same);
    let again = dispatch_step(Some(&7u64), &7u64, same);
    let other = dispatch_step(Some(&8u64), &7u64, same);
    assert(first is Write && again is Repeat && other is Refuse); // checks restart_dispatch_step_rule with restart_dispatch_record_client::one_open_is_recorded_once in restart_dispatch_record::another_open_is_refused
}

fn only_a_written_record_is_read_back() {
    let recorded = dispatch_end::<u64>(true, CommitResolution::Committed);
    let found = dispatch_end::<u64>(false, CommitResolution::Committed);
    let retry = dispatch_end(true, CommitResolution::Retry(7u64));
    let unknown = dispatch_end(true, CommitResolution::Unknown(7u64));
    let repeated = dispatch_end(false, CommitResolution::Unknown(7u64));
    let failed = dispatch_end(true, CommitResolution::Failed(7u64));
    assert(recorded is Recorded && found is Recorded && retry is Again && unknown == DispatchEnd::ReadBack(7u64) && repeated is Again && failed == DispatchEnd::Failed(7u64)); // checks restart_dispatch_end_rule with restart_dispatch_record_client::only_a_written_record_is_read_back in restart_dispatch_record::a_commit_decides_what_happens_next
}

fn a_missing_publication_proves_nothing() {
    let legacy = publication_proved(None);
    let kept = publication_proved(Some(true));
    let lost = publication_proved(Some(false));
    assert(legacy && kept && !lost); // checks restart_dispatch_publication_rule with restart_dispatch_record_client::a_missing_publication_proves_nothing in restart_dispatch_record::an_unconfirmed_record_is_read_at_its_own_time
}

/// The same inputs have one answer.
proof fn dispatch_permitted_has_one_answer<L,
    C,
    F: FnOnce() -> bool,
    G: FnOnce() -> bool,
    H: FnOnce() -> bool,
    I: FnOnce() -> bool>(
    lease: &LeaseObservation<'_>, times: DispatchTimes, parents: &DispatchParents<'_, L, C>, request: F, options: G, retained: H, qualified: I, one: bool, other: bool,
)
    requires
        request.requires(()), options.requires(()), retained.requires(()), qualified.requires(()),
        forall |yes: bool| !(#[trigger] request.ensures((), yes) && request.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] options.ensures((), yes) && options.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] retained.ensures((), yes) && retained.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] qualified.ensures((), yes) && qualified.ensures((), !yes)),
        restart_dispatch_permit_rule(lease, times, parents, request, options, retained, qualified, one),
        restart_dispatch_permit_rule(lease, times, parents, request, options, retained, qualified, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn dispatch_step_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    recorded: Option<&'a T>, requested: &'a T, equal: F, one: DispatchStep, other: DispatchStep,
)
    requires
        forall |left: &'a T, right: &'a T| equal.requires((left, right)),
        recorded matches Some(recorded) ==> cma_core_store::rules::single_answer(equal, (recorded, requested)),
        restart_dispatch_step_rule(recorded, requested, equal, one),
        restart_dispatch_step_rule(recorded, requested, equal, other),
    ensures
        one == other,
{
}

}
