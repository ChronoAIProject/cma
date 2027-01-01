use cma_core_store::agent_worker_store::{skill_claim::rules::ClaimMember, startup_claim::rules::*};
use cma_kit_mongo::guarded::PreemptionOutcome;
use cma_sandbox_domain::{lease::MajorOpKind, status::WorktreeStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn equal(a: &u8, b: &u8) -> (same: bool)
    ensures same == (*a == *b),
{
    *a == *b
}

fn a_live_startup_opens_only_with_the_end_of_its_member() {
    proof { reveal_strlit(""); reveal_strlit("m"); reveal_strlit("nn"); reveal_strlit("uuu"); }
    let start = MajorOpKind::StartAgent;
    let ended = claim_access(&StoredStartup { kind: start, id: "m", owner: "m", until_ms: 5 }, 5, "m", "uuu");
    let own = claim_access(&StoredStartup { kind: start, id: "m", owner: "m", until_ms: 6 }, 5, "m", "uuu");
    let other = claim_access(&StoredStartup { kind: start, id: "m", owner: "nn", until_ms: 6 }, 5, "m", "uuu");
    let unnamed = claim_access(&StoredStartup { kind: start, id: "", owner: "nn", until_ms: 5 }, 5, "m", "uuu");
    assert(ended is Expired && own is Refused && other is EndedMember && unnamed is Refused); // checks startup_access_rule with startup_claim_client::a_live_startup_opens_only_with_the_end_of_its_member in startup_claim::a_live_startup_opens_only_with_the_end_of_its_member
}

fn a_startup_keeps_who_held_it() {
    proof { reveal_strlit(""); reveal_strlit("m"); reveal_strlit("nn"); reveal_strlit("uuu"); }
    let first = claim_custody("uuu", "m", "uuu", "m");
    let waited = claim_custody("uuu", "m", "uuu", "");
    let own = claim_custody("m", "m", "uuu", "");
    let other = claim_custody("nn", "m", "uuu", "");
    assert(first is First && waited is Waited && own is Own && other is Other); // checks startup_holder_rule with startup_claim_client::a_startup_keeps_who_held_it in startup_claim::a_startup_keeps_who_held_it
}

fn a_later_attempt_keeps_the_first_observation() {
    let first = same_observation(None, &1u8, ClaimCustody::Own, 9, equal);
    let in_time = same_observation(Some((&1u8, 10)), &1u8, ClaimCustody::Own, 9, equal);
    let late = same_observation(Some((&1u8, 9)), &1u8, ClaimCustody::Own, 9, equal);
    let waited = same_observation(Some((&1u8, 9)), &1u8, ClaimCustody::Waited, 9, equal);
    let changed = same_observation(Some((&2u8, 10)), &1u8, ClaimCustody::Own, 9, equal);
    assert(first && in_time && !late && waited && !changed); // checks startup_observation_rule with startup_claim_client::a_later_attempt_keeps_the_first_observation in startup_claim::a_later_attempt_keeps_the_first_observation
}

fn a_retry_claims_only_an_untouched_startup() {
    proof { reveal_strlit(""); reveal_strlit("m"); }
    let ordinary = retry_admitted(false, false, "m");
    let untouched = retry_admitted(true, true, "");
    let opened = retry_admitted(true, false, "");
    let based = retry_admitted(true, true, "m");
    assert(ordinary && untouched && !opened && !based); // checks startup_retry_rule with startup_claim_client::a_retry_claims_only_an_untouched_startup in startup_claim::a_retry_claims_only_an_untouched_startup
}

fn a_finished_first_command_ends_the_claim() {
    let without = first_command_waits(false, false);
    let waiting = first_command_waits(true, true);
    let finished = first_command_waits(true, false);
    assert(without && waiting && !finished); // checks first_startup_command_rule with startup_claim_client::a_finished_first_command_ends_the_claim in startup_claim::a_finished_first_command_ends_the_claim
}

fn only_a_creating_worktree_is_claimed() {
    let creating = worktree_unstarted(WorktreeStatus::Creating);
    let ready = worktree_unstarted(WorktreeStatus::Ready);
    assert(creating && !ready); // checks unstarted_worktree_rule with startup_claim_client::only_a_creating_worktree_is_claimed in startup_claim::only_a_creating_worktree_is_claimed
}

fn an_unclaimed_startup_gets_its_first_lease() {
    let lease = UnclaimedLease { fence: 2, origin: 2, phase: OpExecPhase::Executing, deadline_ms: 90 };
    let kept = assigned_terms(&lease, 10, 5, None);
    let waited = assigned_terms(&lease, 10, 5, Some(30));
    let moved = assigned_terms(&UnclaimedLease { origin: 1, ..lease }, 10, 5, None);
    let endless = assigned_terms(&lease, 10, i64::MAX, None);
    assert(kept == Ok::<(i64, i64), AssignRefusal>((15, 90)) && waited == Ok::<(i64, i64), AssignRefusal>((15, 40)) && moved == Err::<(i64, i64), AssignRefusal>(AssignRefusal::NotAdmitted) && endless is Err); // checks assigned_terms_rule with startup_claim_client::an_unclaimed_startup_gets_its_first_lease in startup_claim::an_unclaimed_startup_gets_its_first_lease
}

fn a_takeover_stores_its_own_fence() {
    let taken = preempted(PreemptionOutcome::Applied { fence: 3 }, 3);
    let other = preempted(PreemptionOutcome::Applied { fence: 4 }, 3);
    let missed = preempted(PreemptionOutcome::StaleFence, 3);
    assert(taken && !other && !missed); // checks startup_preemption_rule with startup_claim_client::a_takeover_stores_its_own_fence in startup_claim::a_takeover_stores_its_own_fence
}

fn a_candidate_needs_its_place_and_its_member() {
    proof { reveal_strlit("m"); reveal_strlit("nn"); reveal_strlit("uuu"); }
    let named = ClaimMember { protocol: 2, member: "m", blank: false, local: Some("m") };
    assert("m"@.len() == 1 && "nn"@.len() == 2 && "uuu"@.len() == 3);
    let both = candidate_accepted(true, &named, 2, "uuu");
    let place = candidate_accepted(false, &named, 2, "uuu");
    let member = candidate_accepted(true, &ClaimMember { local: Some("nn"), ..named }, 2, "uuu");
    assert(both && !place && !member); // checks startup_candidate_rule with startup_claim_client::a_candidate_needs_its_place_and_its_member in startup_claim::a_startup_is_asked_for_by_a_named_member
}

proof fn a_later_attempt_has_one_answer<L, F: FnOnce(&L, &L) -> bool>(
    first: Option<(&L, i64)>, stored: &L, custody: ClaimCustody, now_ms: i64, equal: F, one: bool, other: bool,
)
    requires
        first matches Some((first, _)) ==> cma_core_store::rules::answers_once_for(equal, first, stored),
        startup_observation_rule(first, stored, custody, now_ms, equal, one),
        startup_observation_rule(first, stored, custody, now_ms, equal, other),
    ensures one == other,
{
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
        assert(startup_selected(terms, row, now) && !startup_selected(terms, row, now - 1) && !startup_selected(later, row, now) && !startup_selected(elsewhere, row, now) && startup_selected(terms, StartupRow { until_ms: now + 1, ..other }, now) && !startup_selected(terms, StartupRow { until_ms: now + 1, ..row }, now) && !startup_selected(terms, StartupRow { ready_ms: None, ..row }, now) && !startup_selected(terms, StartupRow { status: "ready"@, ..row }, now) && !startup_selected(terms, StartupRow { present: |name: Seq<char>| name == "channel_reuse_cleanup_execution"@, ..row }, now)); // checks startup_due_rule with startup_claim_client::a_due_startup_meets_every_condition in startup_claim::a_startup_is_claimed_from_its_due_row
    }
}

fn a_claim_is_counted_on_the_row_that_was_read(Ghost(row): Ghost<StartupRow<u8>>)
    requires row.agent == "a"@, row.status == "starting"@, row.fence == 7, row.revision == 4, row.lease == 9,
{
    let pin = startup_pin("a", 7, 4, 9u8);
    assert(pin.counted == 1 && startup_pinned(pin, row) && !startup_pinned(pin, StartupRow { fence: 8, ..row }) && !startup_pinned(pin, StartupRow { revision: 5, ..row }) && !startup_pinned(pin, StartupRow { lease: 8, ..row })); // checks startup_claim_pin_rule with startup_claim_client::a_claim_is_counted_on_the_row_that_was_read in startup_claim::a_claim_pins_the_row_that_it_read
}

}
