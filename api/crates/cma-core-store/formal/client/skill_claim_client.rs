use cma_core_store::agent_worker_store::skill_claim::rules::*;
use cma_core_store::work_publication::rules::FenceFailure;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

type Leave = ClaimLeave<u32, u64>;
type Step = Result<u8, Leave>;
type End = ClaimEnd<u8, u64>;

fn transient(code: &u64) -> (result: bool)
    ensures result == (*code == 112),
{
    *code == 112
}

fn conflict(refusal: &u32) -> (result: bool)
    ensures result == (*refusal == 7),
{
    *refusal == 7
}

fn never_asked(refusal: &u32) -> (result: bool)
    requires false,
{
    true
}

fn a_member_claims_for_itself() {
    let named = ClaimMember { protocol: 2, member: "member", blank: false, local: Some("member") };
    let own = member_accepted(&named, 2, "unclaimed");
    let free = member_accepted(&ClaimMember { local: None, ..named }, 2, "unclaimed");
    let other = member_accepted(&ClaimMember { local: Some("members"), ..named }, 2, "unclaimed");
    let old = member_accepted(&ClaimMember { protocol: 1, ..named }, 2, "unclaimed");
    let blank = member_accepted(&ClaimMember { blank: true, ..named }, 2, "unclaimed");
    let mark = member_accepted(&named, 2, "member");
    proof {
        reveal_strlit("member"); reveal_strlit("members"); reveal_strlit("unclaimed");
        assert("member"@.len() != "members"@.len() && "member"@.len() != "unclaimed"@.len());
    }
    assert(own && free && !other && !old && !blank && !mark); // checks skill_member_rule with skill_claim_client::a_member_claims_for_itself in skill_claim::only_a_member_of_this_process_reads_due_skills
}

fn a_page_reads_only_for_an_accepted_member() {
    let empty = due_read(0, 100, true, 1);
    let long = due_read(101, 100, false, 0);
    let stranger = due_read(100, 100, false, 1);
    let idle = due_read(1, 100, true, 0);
    let rows = due_read(100, 100, true, 1);
    assert(empty is InvalidPage && long is InvalidPage && stranger is Nothing && idle is Nothing && rows is Rows); // checks skill_due_read_rule with skill_claim_client::a_page_reads_only_for_an_accepted_member in skill_claim::only_a_member_of_this_process_reads_due_skills
}

fn only_a_full_lease_must_be_readable() {
    let empty = lease_must_read(0);
    let fence = lease_must_read(1);
    let full = lease_must_read(2);
    assert(!empty && !fence && full); // checks skill_lease_read_rule with skill_claim_client::only_a_full_lease_must_be_readable in skill_claim::a_due_row_stands_in_the_shard_of_its_sandbox
}

fn a_due_row_stands_in_its_shard() {
    let name: [u8; 1] = [97];
    let none: [u8; 0] = [];
    let row = DueRow { agent: &name, sandbox: &name, stored_shard: StoredShard::Int32(7), shard: 7, served: true, lease: None };
    let small = due_row(&row);
    let large = due_row(&DueRow { stored_shard: StoredShard::Int64(7), lease: Some(true), ..row });
    let moved = due_row(&DueRow { stored_shard: StoredShard::Int64(8), ..row });
    let untyped = due_row(&DueRow { stored_shard: StoredShard::Other, ..row });
    let foreign = due_row(&DueRow { served: false, ..row });
    let unreadable = due_row(&DueRow { lease: Some(false), ..row });
    let unnamed = due_row(&DueRow { agent: &none, ..row });
    let homeless = due_row(&DueRow { sandbox: &none, ..row });
    assert(small && large && !moved && !untyped && !foreign && !unreadable && !unnamed && !homeless); // checks skill_due_row_rule with skill_claim_client::a_due_row_stands_in_its_shard in skill_claim::a_due_row_stands_in_the_shard_of_its_sandbox
}

fn a_page_ends_at_its_size() {
    let short = page_full(1, 2);
    let full = page_full(2, 2);
    assert(!short && full); // checks skill_page_full_rule with skill_claim_client::a_page_ends_at_its_size in skill_claim::a_due_row_stands_in_the_shard_of_its_sandbox
}

fn a_claim_needs_a_scope_and_a_lease() {
    let start = claim_starts(true, true, 1);
    let stranger = claim_starts(false, true, 1);
    let outside = claim_starts(true, false, 1);
    let short = claim_starts(true, true, 0);
    assert(start && !stranger && !outside && !short); // checks skill_claim_starts_rule with skill_claim_client::a_claim_needs_a_scope_and_a_lease in skill_claim::a_claim_writes_under_its_own_authority
}

fn an_authority_covers_one_agent_in_its_sandbox() {
    let held = HeldAuthority { current: true, member: "member", protocol: 2, agent: "agent", placed: Some(("agent", "sandbox")) };
    let own = authority_covers(&held, "member", 2, "agent", "sandbox");
    let ended = authority_covers(&HeldAuthority { current: false, ..held }, "member", 2, "agent", "sandbox");
    let member = authority_covers(&held, "members", 2, "agent", "sandbox");
    let protocol = authority_covers(&held, "member", 1, "agent", "sandbox");
    let agent = authority_covers(&HeldAuthority { agent: "agents", ..held }, "member", 2, "agent", "sandbox");
    let unplaced = authority_covers(&HeldAuthority { placed: None, ..held }, "member", 2, "agent", "sandbox");
    let elsewhere = authority_covers(&held, "member", 2, "agent", "other");
    let moved = authority_covers(&HeldAuthority { placed: Some(("agents", "sandbox")), ..held }, "member", 2, "agent", "sandbox");
    proof {
        reveal_strlit("member"); reveal_strlit("members"); reveal_strlit("agent"); reveal_strlit("agents"); reveal_strlit("sandbox"); reveal_strlit("other");
        assert("member"@.len() != "members"@.len() && "agent"@.len() != "agents"@.len() && "sandbox"@.len() != "other"@.len());
    }
    assert(own && !ended && !member && !protocol && !agent && !unplaced && !elsewhere && !moved); // checks skill_authority_rule with skill_claim_client::an_authority_covers_one_agent_in_its_sandbox in skill_claim::a_claim_writes_under_its_own_authority
}

fn an_owned_claim_has_an_epoch() {
    let unowned = claim_owner(false, Some(3));
    let refused = claim_owner(true, None);
    let owned = claim_owner(true, Some(3));
    assert(unowned is Unowned && refused is Refused && owned == ClaimOwner::Epoch(3)); // checks skill_owner_rule with skill_claim_client::an_owned_claim_has_an_epoch in skill_claim::a_claim_writes_under_its_own_authority
}

fn the_row_is_still_the_candidate() {
    let same = still_due(("agent", "sandbox"), ("agent", "sandbox"), false, true);
    let agent = still_due(("agents", "sandbox"), ("agent", "sandbox"), false, true);
    let sandbox = still_due(("agent", "other"), ("agent", "sandbox"), false, true);
    let leased = still_due(("agent", "sandbox"), ("agent", "sandbox"), true, true);
    let waiting = still_due(("agent", "sandbox"), ("agent", "sandbox"), false, false);
    proof {
        reveal_strlit("agent"); reveal_strlit("agents"); reveal_strlit("sandbox"); reveal_strlit("other");
        assert("agent"@.len() != "agents"@.len() && "sandbox"@.len() != "other"@.len());
    }
    assert(same && !agent && !sandbox && !leased && !waiting); // checks skill_still_due_rule with skill_claim_client::the_row_is_still_the_candidate in skill_claim::a_claim_lasts_its_whole_lease
}

fn a_claim_lasts_its_whole_lease() {
    let end = claim_expiry(1_000, 500);
    let last = claim_expiry(i64::MAX, 0);
    let over = claim_expiry(i64::MAX, 1);
    let long = claim_expiry(-1, 9_223_372_036_854_775_808);
    assert(end == Some(1_500i64) && last == Some(i64::MAX) && over is None && long is None); // checks skill_claim_expiry_rule with skill_claim_client::a_claim_lasts_its_whole_lease in skill_claim::a_claim_lasts_its_whole_lease
}

fn a_passing_driver_error_runs_again() {
    let again: Leave = driver_leave(112, transient);
    let failed: Leave = driver_leave(9, transient);
    assert(again == Leave::Again && failed == Leave::Failed(9)); // checks skill_driver_error_rule with skill_claim_client::a_passing_driver_error_runs_again in skill_claim::only_a_confirmed_commit_returns_the_skill
}

fn each_outcome_has_its_step() {
    let commit: Step = claim_step(Ok(Some(5)), never_asked, transient);
    let gone: Step = claim_step(Ok(None), never_asked, transient);
    let lost: Step = claim_step(Err(FenceFailure::Domain(7)), conflict, transient);
    let refused: Step = claim_step(Err(FenceFailure::Domain(8)), conflict, transient);
    let again: Step = claim_step(Err(FenceFailure::Driver(112)), never_asked, transient);
    let failed: Step = claim_step(Err(FenceFailure::Driver(9)), never_asked, transient);
    assert(commit == Step::Ok(5) && gone == Step::Err(Leave::Unclaimed) && lost == Step::Err(Leave::Unclaimed) && refused == Step::Err(Leave::Refused(8)) && again == Step::Err(Leave::Again) && failed == Step::Err(Leave::Failed(9))); // checks skill_claim_step_rule with skill_claim_client::each_outcome_has_its_step in skill_claim::only_a_confirmed_commit_returns_the_skill
}

fn only_a_confirmed_commit_claims() {
    let claimed: End = claim_end(5, ClaimReply::Committed);
    let again: End = claim_end(5, ClaimReply::Retry);
    let failed: End = claim_end(5, ClaimReply::Failed(9));
    let unknown: End = claim_end(5, ClaimReply::Unknown(9));
    assert(claimed == End::Claimed(5) && again == End::Again && failed == End::Failed(9) && unknown == End::Failed(9)); // checks skill_claim_end_rule with skill_claim_client::only_a_confirmed_commit_claims in skill_claim::only_a_confirmed_commit_returns_the_skill
}

fn every_commit_result_keeps_its_category() {
    let committed = claim_reply::<u64>(CommitResolution::Committed);
    let again = claim_reply(CommitResolution::Retry(1u64));
    let failed = claim_reply(CommitResolution::Failed(2u64));
    let unknown = claim_reply(CommitResolution::Unknown(3u64));
    assert(committed is Committed && again is Retry && failed == ClaimReply::<u64>::Failed(2) && unknown == ClaimReply::<u64>::Unknown(3)); // checks skill_claim_reply_rule with skill_claim_client::every_commit_result_keeps_its_category in skill_claim::every_end_of_an_attempt_has_its_answer
}

fn only_a_numbered_operation_has_a_fence() {
    let none = claim_fence(0);
    let first = claim_fence(1);
    let last = claim_fence(u64::MAX);
    assert(none is None && first == Some(1u64) && last == Some(u64::MAX)); // checks skill_claim_fence_rule with skill_claim_client::only_a_numbered_operation_has_a_fence in skill_claim::every_end_of_an_attempt_has_its_answer
}

fn converted(error: u64) -> (refusal: u32)
    ensures refusal == error % 1000 + 1000,
{
    (error % 1000) as u32 + 1000
}

type Answer = Result<Option<Option<u8>>, u32>;

fn an_attempt_without_a_commit_claims_nothing() {
    let again: Answer = attempt_left(Leave::Again, converted);
    let unclaimed: Answer = attempt_left(Leave::Unclaimed, converted);
    let refused: Answer = attempt_left(Leave::Refused(8), converted);
    let failed: Answer = attempt_left(Leave::Failed(9), converted);
    assert(again == Answer::Ok(None) && unclaimed == Answer::Ok(Some(None)) && refused == Answer::Err(8) && failed == Answer::Err(1009)); // checks skill_attempt_left_rule with skill_claim_client::an_attempt_without_a_commit_claims_nothing in skill_claim::every_end_of_an_attempt_has_its_answer
}

fn an_attempt_after_its_commit_claims_or_repeats() {
    let claimed: Answer = attempt_ended(End::Claimed(5), converted);
    let again: Answer = attempt_ended(End::Again, converted);
    let failed: Answer = attempt_ended(End::Failed(9), converted);
    assert(claimed == Answer::Ok(Some(Some(5))) && again == Answer::Ok(None) && failed == Answer::Err(1009)); // checks skill_attempt_ended_rule with skill_claim_client::an_attempt_after_its_commit_claims_or_repeats in skill_claim::every_end_of_an_attempt_has_its_answer
}

proof fn an_attempt_left_has_one_answer<A, D, E, F: FnOnce(E) -> D>(
    leave: ClaimLeave<D, E>, convert: F, one: Result<Option<Option<A>>, D>, other: Result<Option<Option<A>>, D>,
)
    requires
        leave matches ClaimLeave::Failed(error) ==> cma_core_store::rules::answers_one_result_to(convert, error),
        skill_attempt_left_rule(leave, convert, one),
        skill_attempt_left_rule(leave, convert, other),
    ensures one == other,
{
}

proof fn an_attempt_ended_has_one_answer<A, D, E, F: FnOnce(E) -> D>(
    end: ClaimEnd<A, E>, convert: F, one: Result<Option<Option<A>>, D>, other: Result<Option<Option<A>>, D>,
)
    requires
        end matches ClaimEnd::Failed(error) ==> cma_core_store::rules::answers_one_result_to(convert, error),
        skill_attempt_ended_rule(end, convert, one),
        skill_attempt_ended_rule(end, convert, other),
    ensures one == other,
{
}

/// The same inputs have one answer.
proof fn driver_leave_has_one_answer<D, E, F: Fn(&E) -> bool>(
    error: E, transient: F, one: ClaimLeave<D, E>, other: ClaimLeave<D, E>,
)
    requires
        transient.requires((&error,)),
        forall |yes: bool| !(#[trigger] transient.ensures((&error,), yes) && transient.ensures((&error,), !yes)),
        skill_driver_error_rule(error, transient, one),
        skill_driver_error_rule(error, transient, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn claim_step_has_one_answer<A, D, E, G: Fn(&D) -> bool, F: Fn(&E) -> bool>(
    outcome: Result<Option<A>, FenceFailure<D, E>>, conflict: G, transient: F, one: Result<A, ClaimLeave<D, E>>, other: Result<A, ClaimLeave<D, E>>,
)
    requires
        skill_step_known(outcome, conflict, transient),
        outcome matches Err(FenceFailure::Domain(refusal)) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&refusal,), yes) && conflict.ensures((&refusal,), !yes))),
        outcome matches Err(FenceFailure::Driver(error)) ==> (forall |yes: bool| !(#[trigger] transient.ensures((&error,), yes) && transient.ensures((&error,), !yes))),
        skill_claim_step_rule(outcome, conflict, transient, one),
        skill_claim_step_rule(outcome, conflict, transient, other),
    ensures
        one == other,
{
}

} // verus!
