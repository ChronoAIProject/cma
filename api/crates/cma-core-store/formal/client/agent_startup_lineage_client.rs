use cma_core_store::agent_log_segments::startup_failure::lineage::rules::*;
use cma_core_store::agent_log_segments::startup_failure::scope_answer::rules::ScopeAnswer;
use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind};
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {

pub fn only_a_running_untouched_startup_is_refused(untouched: bool) {
    let own = refusal_admitted(MajorOpKind::StartAgent, OpExecPhase::Executing, untouched);
    let ending = refusal_admitted(MajorOpKind::StartAgent, OpExecPhase::FencingRollback, untouched);
    assert(own == untouched && !ending); // checks startup_refusal_admission_rule with agent_startup_lineage_client::only_a_running_untouched_startup_is_refused in agent_startup_lineage::only_a_running_untouched_startup_is_refused
}

fn lease(fence: u64, origin: u64, until_ms: i64) -> (lease: LeaseObservation<'static>)
    ensures
        (lease.id@, lease.owner@, lease.fence, lease.origin) == ("start"@, "member"@, fence, origin),
        lease.kind is StartAgent && lease.phase is Executing && lease.deadline_ms == 90,
{
    LeaseObservation {
        id: "start", kind: MajorOpKind::StartAgent, fence, owner: "member", until_ms, deadline_ms: 90,
        phase: OpExecPhase::Executing, origin,
    }
}

pub fn a_renewed_lease_names_the_same_operation() {
    let claimed = lease(4, 2, 30);
    let renewed = same_operation(&lease(4, 2, 60), &claimed);
    let taken = same_operation(&lease(5, 2, 30), &claimed);
    let other = same_operation(&lease(4, 3, 30), &claimed);
    assert(renewed && !taken && !other); // checks startup_operation_rule with agent_startup_lineage_client::a_renewed_lease_names_the_same_operation in agent_startup_lineage::a_renewed_lease_names_the_same_operation
}

pub fn only_an_unopened_startup_is_refused(recorded: bool) {
    let record = || -> (same: Result<bool, u8>) ensures same == Ok::<bool, u8>(recorded), { Ok(recorded) };
    let claimed = lease(4, 2, 30);
    let own = unopened_startup(true, Some(&lease(4, 2, 60)), &claimed, record);
    let touched = unopened_startup(false, Some(&lease(4, 2, 60)), &claimed, record);
    let taken = unopened_startup(true, Some(&lease(5, 2, 30)), &claimed, record);
    let ended = unopened_startup(true, None, &claimed, record);
    assert(own == Ok::<bool, u8>(recorded));
    assert(touched == Ok::<bool, u8>(false) && taken == Ok::<bool, u8>(false) && ended == Ok::<bool, u8>(false)); // checks startup_unopened_rule with agent_startup_lineage_client::only_an_unopened_startup_is_refused in agent_startup_lineage::only_an_unopened_startup_is_refused
}

fn parents<'a>(runtime: Option<&'a u8>, home: &'a u8, fence: Option<u64>) -> (parents: ParentIdentity<'a, u8, u8>)
    ensures
        parent_names(&parents) == (("sandbox"@, "then"@), ("workspace"@, "main"@, "now"@), (fence, Some(3u64), 7u64)),
        parents.runtime == runtime && parents.home == home,
{
    ParentIdentity {
        sandbox: "sandbox", sandbox_created: "then", sandbox_fence: fence, runtime, generation: 7, home,
        workspace: "workspace", workspace_name: "main", workspace_created: "now", workspace_fence: Some(3),
    }
}

pub fn a_startup_knows_its_parents_by_what_never_changes() {
    let equal = |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b), { *a == *b };
    let claimed = parents(Some(&1u8), &2u8, None);
    let own = same_parents(&parents(Some(&1u8), &2u8, None), &claimed, (equal, equal));
    let rebound = same_parents(&parents(Some(&5u8), &2u8, None), &claimed, (equal, equal));
    let unbound = same_parents(&parents(None, &2u8, None), &parents(None, &2u8, None), (equal, equal));
    let moved = same_parents(&parents(Some(&1u8), &6u8, None), &claimed, (equal, equal));
    let fenced = same_parents(&parents(Some(&1u8), &2u8, Some(4)), &claimed, (equal, equal));
    assert(fenced ==> parent_names(&claimed).2.0 == Some(4u64));
    assert(own && !rebound && !unbound && !moved && !fenced); // checks startup_parent_identity_rule with agent_startup_lineage_client::a_startup_knows_its_parents_by_what_never_changes in agent_startup_lineage::a_startup_knows_its_parents_by_what_never_changes
}

pub fn a_startup_is_refused_below_a_foreign_or_changed_workspace() {
    proof {
        reveal_strlit("");
        reveal_strlit("owner");
        reveal_strlit("other");
        reveal_strlit("base");
        reveal_strlit("next");
        assert("owner"@[0] != "other"@[0] || "owner"@[1] != "other"@[1]);
        assert("base"@[0] != "next"@[0]);
        assert("base"@.len() != ""@.len());
    }
    let equal = |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b), { *a == *b };
    let own = Lineage { claimed_parents: true, owner: "owner", agent_owner: "owner", commit: Some("base"), base: "base" };
    let foreign = Lineage { claimed_parents: true, owner: "other", agent_owner: "owner", commit: Some("base"), base: "base" };
    let changed = Lineage { claimed_parents: true, owner: "owner", agent_owner: "owner", commit: Some("next"), base: "base" };
    let unmade = Lineage { claimed_parents: true, owner: "owner", agent_owner: "owner", commit: None, base: "" };
    let unknown = Lineage { claimed_parents: false, owner: "other", agent_owner: "owner", commit: None, base: "base" };
    let keeps = lineage_step(Some((&own, &1u8)), None, equal);
    let refuses = lineage_step(Some((&foreign, &1u8)), None, equal);
    let updated = lineage_step(Some((&changed, &1u8)), Some(&1u8), equal);
    let made = lineage_step(Some((&unmade, &1u8)), None, equal);
    let other = lineage_step(Some((&unknown, &1u8)), Some(&1u8), equal);
    let moved = lineage_step(Some((&foreign, &1u8)), Some(&2u8), equal);
    let restored = lineage_step(Some((&own, &1u8)), Some(&1u8), equal);
    let gone = lineage_step(None, Some(&1u8), equal);
    assert(keeps is Keep && refuses is Reject && updated is Reject && made is Keep && other is Keep);
    assert(moved is Conflict && restored is Conflict && gone is Conflict); // checks startup_found_parents_rule with agent_startup_lineage_client::a_startup_is_refused_below_a_foreign_or_changed_workspace in agent_startup_lineage::a_startup_is_refused_below_a_foreign_or_changed_workspace
}

pub fn a_refused_startup_fails_only_its_waiting_command(pending: bool) {
    let equal = |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b), { *a == *b };
    let none = StartedCommand { receipt: None, hold: None };
    let own = StartedCommand { receipt: Some(&1u8), hold: Some("hold") };
    let free = StartedCommand { receipt: Some(&1u8), hold: None };
    let other = StartedCommand { receipt: Some(&2u8), hold: Some("hold") };
    let quiet = command_waits(&none, &none, pending, equal);
    let waits = command_waits(&own, &own, pending, equal);
    let changed = command_waits(&other, &own, true, equal);
    let released = command_waits(&free, &own, true, equal);
    let new = command_waits(&own, &none, true, equal);
    assert(quiet && waits == pending && !changed && !released && !new); // checks startup_waiting_command_rule with agent_startup_lineage_client::a_refused_startup_fails_only_its_waiting_command in agent_startup_lineage::a_refused_startup_fails_only_its_waiting_command
}

pub fn a_refusal_is_committed_only_while_it_is_current() {
    let conflict = |error: &u8| -> (conflict: bool) ensures conflict == (*error == 3), { *error == 3 };
    let written: ScopeAnswer<RefusalEnd<u8>> = refusal_end(Ok(true), conflict, 0, 5);
    let kept: ScopeAnswer<RefusalEnd<u8>> = refusal_end(Ok(false), conflict, 0, 5);
    let again = refusal_end(Err(3u8), conflict, 3, 5);
    let last = refusal_end(Err(3u8), conflict, 4, 5);
    let failed = refusal_end(Err(4u8), conflict, 0, 5);
    assert(written == (ScopeAnswer::IfCurrent { current: RefusalEnd::<u8>::Commit, lapsed: RefusalEnd::<u8>::Keep }) && kept == ScopeAnswer::Final(RefusalEnd::<u8>::Keep) && again == ScopeAnswer::Final(RefusalEnd::Repeat(3u8)) && last == ScopeAnswer::Final(RefusalEnd::Fail(3u8)) && failed == ScopeAnswer::Final(RefusalEnd::Fail(4u8))); // checks startup_refusal_end_rule with agent_startup_lineage_client::a_refusal_is_committed_only_while_it_is_current in agent_startup_lineage::a_refusal_is_committed_only_while_it_is_current
}

/// The same inputs have one answer.
proof fn unopened_startup_has_one_answer<E, Call3: FnOnce() -> Result<bool, E>>(
    untouched: bool, stored: Option<&LeaseObservation<'_>>, claimed: &LeaseObservation<'_>, same_record: Call3, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        cma_core_store::rules::answers_one_result(same_record),
        startup_unopened_rule(untouched, stored, claimed, same_record, one),
        startup_unopened_rule(untouched, stored, claimed, same_record, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn same_parents_has_one_answer<R, H, Same1: FnOnce(&R, &R) -> bool, Same2: FnOnce(&H, &H) -> bool>(
    held: &ParentIdentity<'_, R, H>, claimed: &ParentIdentity<'_, R, H>, same: (Same1, Same2), one: bool, other: bool,
)
    requires
        held.runtime matches Some(stored) ==> claimed.runtime matches Some(named)
            ==> cma_core_store::rules::answers_one_result_for(same.0, stored, named),
        cma_core_store::rules::answers_one_result_for(same.1, held.home, claimed.home),
        startup_parent_identity_rule(held, claimed, same, one),
        startup_parent_identity_rule(held, claimed, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn lineage_step_has_one_answer<P, Call2: FnOnce(&P, &P) -> bool>(
    found: Option<(&Lineage<'_>, &P)>, refused: Option<&P>, same: Call2, one: LineageStep, other: LineageStep,
)
    requires
        found matches Some((_, parents)) ==> refused matches Some(earlier)
            ==> cma_core_store::rules::answers_one_result_for(same, earlier, parents),
        startup_found_parents_rule(found, refused, same, one),
        startup_found_parents_rule(found, refused, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn command_waits_has_one_answer<R, Call3: FnOnce(&R, &R) -> bool>(
    stored: &StartedCommand<'_, R>, claimed: &StartedCommand<'_, R>, pending: bool, same: Call3, one: bool, other: bool,
)
    requires
        stored.receipt matches Some(held) ==> claimed.receipt matches Some(named)
            ==> cma_core_store::rules::answers_one_result_for(same, held, named),
        startup_waiting_command_rule(stored, claimed, pending, same, one),
        startup_waiting_command_rule(stored, claimed, pending, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn refusal_end_has_one_answer<E, Call1: FnOnce(&E) -> bool>(
    written: Result<bool, E>, conflicting: Call1, attempt: usize, attempts: usize, one: ScopeAnswer<RefusalEnd<E>>, other: ScopeAnswer<RefusalEnd<E>>,
)
    requires
        written matches Err(error) ==> cma_core_store::rules::answers_one_result_to(conflicting, &error), attempt < usize::MAX,
        startup_refusal_end_rule(written, conflicting, attempt, attempts, one),
        startup_refusal_end_rule(written, conflicting, attempt, attempts, other),
    ensures
        one == other,
{
}

}
