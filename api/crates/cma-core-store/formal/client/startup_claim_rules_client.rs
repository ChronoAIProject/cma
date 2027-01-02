use cma_core_store::operation_rules::startup_claim_rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::WorktreeStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn a_member_looks_only_inside_its_own_scope() {
    proof { reveal_strlit(""); reveal_strlit("m"); reveal_strlit("nn"); reveal_strlit("uuu"); }
    let scope = ClaimScope { placed: true, protocol: 3, member: "m", local: Some("m") };
    let own = claim_scope_admits(&scope, 3, "uuu");
    let alone = claim_scope_admits(&ClaimScope { local: None, ..scope }, 3, "uuu");
    let outside = claim_scope_admits(&ClaimScope { placed: false, ..scope }, 3, "uuu");
    let older = claim_scope_admits(&scope, 4, "uuu");
    let unnamed = claim_scope_admits(&ClaimScope { member: "", local: None, ..scope }, 3, "uuu");
    let sentinel = claim_scope_admits(&ClaimScope { member: "uuu", local: None, ..scope }, 3, "uuu");
    let other = claim_scope_admits(&ClaimScope { local: Some("nn"), ..scope }, 3, "uuu");
    assert(own && alone && !outside && !older && !unnamed && !sentinel && !other); // checks startup_scope_rule with startup_claim_rules_client::a_member_looks_only_inside_its_own_scope in startup_claim_rules::a_member_looks_only_inside_its_own_scope
}

fn a_live_startup_opens_only_with_the_end_of_its_member() {
    proof { reveal_strlit(""); reveal_strlit("m"); reveal_strlit("nn"); reveal_strlit("uuu"); }
    let start = MajorOpKind::StartAgent;
    let ended = claim_access(&StoredStartup { kind: start, id: "m", owner: "m", until_ms: 5 }, 5, "m", "uuu");
    let own = claim_access(&StoredStartup { kind: start, id: "m", owner: "m", until_ms: 6 }, 5, "m", "uuu");
    let other = claim_access(&StoredStartup { kind: start, id: "m", owner: "nn", until_ms: 6 }, 5, "m", "uuu");
    let unnamed = claim_access(&StoredStartup { kind: start, id: "", owner: "nn", until_ms: 5 }, 5, "m", "uuu");
    assert(ended is Expired && own is Refused && other is EndedMember && unnamed is Refused); // checks startup_access_rule with startup_claim_rules_client::a_live_startup_opens_only_with_the_end_of_its_member in startup_claim_rules::a_live_startup_opens_only_with_the_end
}

fn a_startup_keeps_who_held_it() {
    proof { reveal_strlit(""); reveal_strlit("m"); reveal_strlit("nn"); reveal_strlit("uuu"); }
    let first = claim_custody("uuu", "m", "uuu", "m");
    let waited = claim_custody("uuu", "m", "uuu", "");
    let own = claim_custody("m", "m", "uuu", "");
    let other = claim_custody("nn", "m", "uuu", "");
    assert(first is First && waited is Waited && own is Own && other is Other); // checks startup_holder_rule with startup_claim_rules_client::a_startup_keeps_who_held_it in startup_claim_rules::a_startup_keeps_who_held_it
}

fn a_retry_claims_only_an_untouched_startup() {
    proof { reveal_strlit(""); reveal_strlit("m"); }
    let ordinary = retry_admitted(false, false, "m");
    let untouched = retry_admitted(true, true, "");
    let opened = retry_admitted(true, false, "");
    let based = retry_admitted(true, true, "m");
    assert(ordinary && untouched && !opened && !based); // checks startup_retry_rule with startup_claim_rules_client::a_retry_claims_only_an_untouched_startup in startup_claim_rules::a_retry_claims_only_an_untouched_startup
}

fn a_finished_first_command_ends_the_claim() {
    let without = first_command_waits(false, false);
    let waiting = first_command_waits(true, true);
    let finished = first_command_waits(true, false);
    assert(without && waiting && !finished); // checks first_startup_command_rule with startup_claim_rules_client::a_finished_first_command_ends_the_claim in startup_claim_rules::a_finished_first_command_ends_the_claim
}

fn only_a_creating_worktree_is_claimed() {
    let creating = worktree_unstarted(WorktreeStatus::Creating);
    let ready = worktree_unstarted(WorktreeStatus::Ready);
    assert(creating && !ready); // checks unstarted_worktree_rule with startup_claim_rules_client::only_a_creating_worktree_is_claimed in startup_claim_rules::only_a_creating_worktree_is_claimed
}

fn an_unclaimed_startup_gets_its_first_lease() {
    let lease = UnclaimedLease { fence: 2, origin: 2, phase: OpExecPhase::Executing, deadline_ms: 90 };
    let kept = assigned_terms(&lease, 10, 5, None);
    let waited = assigned_terms(&lease, 10, 5, Some(30));
    let moved = assigned_terms(&UnclaimedLease { origin: 1, ..lease }, 10, 5, None);
    let endless = assigned_terms(&lease, 10, i64::MAX, None);
    let both = assigned_terms(&lease, i64::MAX, 1, Some(1));
    let late = assigned_terms(&lease, i64::MAX, 0, Some(1));
    assert(kept == Ok::<(i64, i64), AssignRefusal>((15, 90)) && waited == Ok::<(i64, i64), AssignRefusal>((15, 40)) && moved == Err::<(i64, i64), AssignRefusal>(AssignRefusal::NotAdmitted) && endless == Err::<(i64, i64), AssignRefusal>(AssignRefusal::Lease) && both == Err::<(i64, i64), AssignRefusal>(AssignRefusal::Lease) && late == Err::<(i64, i64), AssignRefusal>(AssignRefusal::Deadline)); // checks assigned_terms_rule with startup_claim_rules_client::an_unclaimed_startup_gets_its_first_lease in startup_claim_rules::an_unclaimed_startup_gets_its_first_lease
}

fn a_due_startup_meets_every_condition(Ghost(row): Ghost<StartupRow<()>>, Ghost(now): Ghost<int>)
    requires
        row.agent == "a"@, row.sandbox == "s"@, row.shard == 7, row.status == "starting"@, row.kind == "start_agent"@,
        forall |name: Seq<char>| !#[trigger] (row.present)(name), (row.ready_by)("t"@), row.ready_ms == Some(now),
        row.owner == "m"@, row.until_ms == now, row.revision == 4,
{
    proof { reveal_strlit("m"); reveal_strlit("nn"); reveal_strlit("uuu"); reveal_strlit("starting"); reveal_strlit("ready"); }
    let served = [7u16];
    let asked = AskedClaim { agent: "a", sandbox: "s", shard: 7, served: &served, member: "m", now: "t", retry_revision: Some(4) };
    let terms = due_terms(&asked, "uuu");
    let later = due_terms(&AskedClaim { retry_revision: Some(5), ..asked }, "uuu");
    let elsewhere = due_terms(&AskedClaim { shard: 8, ..asked }, "uuu");
    proof {
        assert(served@[0] == 7u16);
        let other = StartupRow { owner: "nn"@, ..row };
        assert("nn"@.len() == 2 && "m"@.len() == 1 && "uuu"@.len() == 3 && "starting"@.len() == 8 && "ready"@.len() == 5);
        assert(startup_selected(terms, row, now) && !startup_selected(terms, row, now - 1) && !startup_selected(later, row, now) && !startup_selected(elsewhere, row, now) && startup_selected(terms, StartupRow { until_ms: now + 1, ..other }, now) && !startup_selected(terms, StartupRow { until_ms: now + 1, ..row }, now) && !startup_selected(terms, StartupRow { ready_ms: None, ..row }, now) && !startup_selected(terms, StartupRow { status: "ready"@, ..row }, now) && !startup_selected(terms, StartupRow { present: |name: Seq<char>| name == "channel_reuse_cleanup_execution"@, ..row }, now)); // checks startup_due_rule with startup_claim_rules_client::a_due_startup_meets_every_condition in startup_claim_rules::a_due_startup_meets_every_condition
    }
}

fn a_claim_is_counted_on_the_row_that_was_read(Ghost(row): Ghost<StartupRow<u8>>)
    requires row.agent == "a"@, row.status == "starting"@, row.fence == 7, row.revision == 4, row.lease == 9,
{
    let pin = startup_pin("a", 7, 4, 9u8);
    assert(pin.counted == 1 && startup_pinned(pin, row) && !startup_pinned(pin, StartupRow { fence: 8, ..row }) && !startup_pinned(pin, StartupRow { revision: 5, ..row }) && !startup_pinned(pin, StartupRow { lease: 8, ..row })); // checks startup_claim_pin_rule with startup_claim_rules_client::a_claim_is_counted_on_the_row_that_was_read in startup_claim_rules::a_claim_is_counted_on_the_row_that_was_read
}

fn a_waiting_startup_gets_its_whole_budget() {
    let lease = UnclaimedLease { fence: 2, origin: 2, phase: OpExecPhase::Executing, deadline_ms: 90 };
    let first = lease_change(ClaimCustody::First, &lease, 10, 5, 60);
    let waited = lease_change(ClaimCustody::Waited, &lease, 10, 5, 60);
    let own = lease_change(ClaimCustody::Own, &lease, 10, 5, 60);
    let other = lease_change(ClaimCustody::Other, &UnclaimedLease { fence: 3, ..lease }, 10, 5, 60);
    let moved = lease_change(ClaimCustody::First, &UnclaimedLease { fence: 3, ..lease }, 10, 5, 60);
    let both = lease_change(ClaimCustody::Waited, &lease, i64::MAX, 1, 1);
    let late = lease_change(ClaimCustody::Waited, &lease, i64::MAX, 0, 1);
    assert(first == Ok::<LeaseChange, AssignRefusal>(LeaseChange::Assign { until_ms: 15, deadline_ms: 90 }) && waited == Ok::<LeaseChange, AssignRefusal>(LeaseChange::Assign { until_ms: 15, deadline_ms: 70 }) && own == Ok::<LeaseChange, AssignRefusal>(LeaseChange::Reacquire) && other == Ok::<LeaseChange, AssignRefusal>(LeaseChange::TakeOver) && moved == Err::<LeaseChange, AssignRefusal>(AssignRefusal::NotAdmitted) && both == Err::<LeaseChange, AssignRefusal>(AssignRefusal::Lease) && late == Err::<LeaseChange, AssignRefusal>(AssignRefusal::Deadline)); // checks startup_lease_change_rule with startup_claim_rules_client::a_waiting_startup_gets_its_whole_budget in startup_claim_rules::a_waiting_startup_gets_its_whole_budget
}

fn a_later_attempt_keeps_what_the_first_saw() {
    let first = observation_stands(None, ClaimCustody::Own, 9);
    let in_time = observation_stands(Some((true, 10)), ClaimCustody::Own, 9);
    let late = observation_stands(Some((true, 9)), ClaimCustody::Own, 9);
    let waited = observation_stands(Some((true, 9)), ClaimCustody::Waited, 9);
    let changed = observation_stands(Some((false, 10)), ClaimCustody::Waited, 9);
    assert(first && in_time && !late && waited && !changed); // checks startup_first_observation_rule with startup_claim_rules_client::a_later_attempt_keeps_what_the_first_saw in startup_claim_rules::a_later_attempt_keeps_what_the_first_saw
}

fn a_claim_writes_only_after_every_check<R, P, C, L, F: Copy>(facts: &ClaimFacts<'_, R, P, C, L, F>) {
    let step = claim_step(facts);
    let ghost writes = step is AssignMember || step is ReplaceLease || step is Claimed;
    let ghost pins = step is PinParents || step is PinClaim || step is ChangeLease;
    let ghost first = facts.custody is First || facts.custody is Waited;
    assert((writes ==> startup_is_ready_to_write(facts)) && (pins ==> startup_may_start(facts)) && (step is AssignMember ==> first) && (step is ReplaceLease ==> !first) && (step is Claimed ==> yes(facts.written)) && (facts.access is Refused ==> step is ReadStartup || step is Refused)); // checks startup_claim_step_rule with startup_claim_rules_client::a_claim_writes_only_after_every_check in startup_claim_rules::a_claim_takes_every_step_in_one_order
}

}
