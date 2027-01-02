use cma_core_store::agent_lifecycle_operations::rules::*;
use vstd::prelude::*;

verus! {

fn a_takeover_names_its_exact_claim() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let exact = takeover_claim(1, "a", "a");
    let other = takeover_claim(1, "a", "bb");
    let none = takeover_claim(0, "a", "a");
    assert(exact && !other && !none); // checks lifecycle_takeover_claim_rule with lifecycle_claims_client::a_takeover_names_its_exact_claim in lifecycle_claims::a_takeover_names_its_exact_claim
}

fn a_token_holds_only_its_stored_claim() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let held = claim_held(Some(("a", 2)), true, Some(("a", 2)));
    let holder = claim_held(Some(("a", 2)), true, Some(("bb", 2)));
    let fence = claim_held(Some(("a", 2)), true, Some(("a", 3)));
    let token = claim_held(Some(("a", 2)), false, Some(("a", 2)));
    let unnamed = claim_held(None, true, Some(("a", 2)));
    let empty = claim_held(Some(("a", 2)), true, None);
    assert(held && !holder && !fence && !token && !unnamed && !empty); // checks lifecycle_held_rule with lifecycle_claims_client::a_token_holds_only_its_stored_claim in lifecycle_claims::a_token_holds_only_its_stored_claim
}

fn a_seal_writes_exactly_one_operation() {
    let one = claim_sealed(1);
    let none = claim_sealed(0);
    let two = claim_sealed(2);
    assert(one && !none && !two); // checks lifecycle_sealed_rule with lifecycle_claims_client::a_seal_writes_exactly_one_operation in lifecycle_claims::a_seal_needs_the_live_claim_of_its_owner
}

fn each_scan_claims_its_own_operations() {
    let connection = claim_scope(true);
    let work = claim_scope(false);
    assert(connection is Connection && work is Work); // checks lifecycle_scope_rule with lifecycle_claims_client::each_scan_claims_its_own_operations in lifecycle_claims::each_scan_claims_its_own_operations
}

fn a_search_without_a_holder_ends() {
    let none = holders_left(0);
    let one = holders_left(1);
    assert(!none && one); // checks lifecycle_holders_rule with lifecycle_claims_client::a_search_without_a_holder_ends in lifecycle_claims::a_search_without_a_holder_ends
}

fn a_member_takes_nothing_over_from_itself() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let other = takeover_allowed("a", "bb", 9223372036854775806);
    let same = takeover_allowed("a", "a", 1);
    let full = takeover_allowed("a", "bb", 9223372036854775807);
    assert(other && !same && !full); // checks lifecycle_takeover_rule with lifecycle_claims_client::a_member_takes_nothing_over_from_itself in lifecycle_claims::a_member_takes_nothing_over_from_itself
}

fn a_lost_takeover_is_superseded() {
    let applied = takeover_outcome(true);
    let superseded = takeover_outcome(false);
    assert(applied@ == "applied"@ && superseded@ == "superseded"@); // checks lifecycle_outcome_rule with lifecycle_claims_client::a_lost_takeover_is_superseded in lifecycle_claims::a_takeover_replaces_only_the_claim_that_was_read
}

fn a_claim_needs_a_named_member() {
    let empty = claim_member(0);
    let named = claim_member(1);
    assert(!empty && named); // checks lifecycle_member_rule with lifecycle_claims_client::a_claim_needs_a_named_member in lifecycle_claims::a_claim_needs_a_named_member
}

fn a_takeover_counts_from_the_compared_fence() {
    let exact = fence_source(Some(7));
    let imported = fence_source(None);
    assert(exact == FenceSource::Exact(7) && imported is Imported); // checks lifecycle_fence_rule with lifecycle_claims_client::a_takeover_counts_from_the_compared_fence in lifecycle_claims::a_claim_counts_attempts_and_fence
}

fn only_the_current_version_is_read() {
    let current = operation_version(1);
    let older = operation_version(0);
    let newer = operation_version(2);
    assert(current && !older && !newer); // checks lifecycle_version_rule with lifecycle_claims_client::only_the_current_version_is_read in lifecycle_winner::another_version_is_refused
}

fn another_request_gets_no_answer() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let same = same_request("a", "a");
    let other = same_request("a", "bb");
    assert(same && !other); // checks lifecycle_request_rule with lifecycle_claims_client::another_request_gets_no_answer in lifecycle_winner::only_the_same_request_is_answered
}

fn an_invisible_winner_is_refused() {
    let found = visible_winner(Some(7u8));
    let none = visible_winner(None::<u8>);
    assert(found == Ok::<u8, NotVisible>(7u8) && none is Err); // checks lifecycle_winner_rule with lifecycle_claims_client::an_invisible_winner_is_refused in lifecycle_winner::a_winner_is_read_at_the_time_of_its_loser
}

fn running_work_waits_for_the_end_of_its_lease(Ghost(row): Ghost<StoredOperation>, Ghost(now): Ghost<int>)
    requires row.status == "running"@, (row.time)("lease_expires_at"@) == StoredTime::At(now), (row.time)("retry_at"@) is Null,
{
    proof { reveal_strlit("running"); reveal_strlit("ready"); reveal_strlit("queued"); reveal_strlit("waiting_for_connection"); }
    let work = scope_terms(ClaimScope::Work);
    let connection = scope_terms(ClaimScope::Connection);
    assert(scope_selected(work, row, now) && !scope_selected(work, row, now - 1) && !scope_selected(connection, row, now)); // checks lifecycle_terms_rule with lifecycle_claims_client::running_work_waits_for_the_end_of_its_lease in lifecycle_claims::each_scan_claims_its_own_operations
}

fn a_time_is_due_when_unset_or_reached() {
    let test = due_test();
    assert(due_selected(test, StoredTime::Missing, 5) && due_selected(test, StoredTime::Null, 5) && due_selected(test, StoredTime::At(5), 5) && !due_selected(test, StoredTime::At(6), 5) && !due_selected(test, StoredTime::Array, 5)); // checks lifecycle_due_rule with lifecycle_claims_client::a_time_is_due_when_unset_or_reached in lifecycle_claims::each_scan_claims_its_own_operations
}

fn only_running_or_ready_work_is_held() {
    proof { reveal_strlit("running"); reveal_strlit("ready"); reveal_strlit("queued"); }
    let running = held_status("running");
    let ready = held_status("ready");
    let queued = held_status("queued");
    assert(running && ready && !queued); // checks lifecycle_held_status_rule with lifecycle_claims_client::only_running_or_ready_work_is_held in lifecycle_claims::only_running_or_ready_work_is_taken_over
}

fn a_lost_claim_meets_every_condition() {
    proof { reveal_strlit("running"); reveal_strlit("ready"); reveal_strlit("queued"); reveal_strlit("a"); reveal_strlit("bb"); reveal_strlit("ccc"); }
    let others: &[String] = &["bb".to_owned(), "ccc".to_owned()];
    let own: &[String] = &["bb".to_owned(), "a".to_owned()];
    let shards: [u16; 2] = [4, 9];
    assert(shards@[1] == 9u16);
    let found = FoundClaim { schema_version: 1, status: "ready", member_bound: true, holder: Some("a"), shard: Some(9) };
    let lost = lost_claim(&found, others, &shards, false);
    let unsharded = lost_claim(&FoundClaim { shard: None, ..found }, others, &shards, true);
    let older = lost_claim(&FoundClaim { schema_version: 2, ..found }, others, &shards, true);
    let queued = lost_claim(&FoundClaim { status: "queued", ..found }, others, &shards, true);
    let unbound = lost_claim(&FoundClaim { member_bound: false, ..found }, others, &shards, true);
    assert(own@[1]@ == "a"@);
    let live = lost_claim(&found, own, &shards, true);
    let unnamed = lost_claim(&FoundClaim { holder: None, ..found }, others, &shards, true);
    let elsewhere = lost_claim(&FoundClaim { shard: Some(5), ..found }, others, &shards, true);
    let unasked = lost_claim(&FoundClaim { shard: None, ..found }, others, &shards, false);
    assert(lost && unsharded && !older && !queued && !unbound && !live && !unnamed && !elsewhere && !unasked); // checks lifecycle_lost_rule with lifecycle_claims_client::a_lost_claim_meets_every_condition in lifecycle_claims::a_found_claim_is_judged_again
}

fn a_takeover_compares_the_whole_claim() {
    proof { reveal_strlit("running"); reveal_strlit("ready"); reveal_strlit("queued"); }
    let read = ReadClaim { status: "running", shard: Some(7), holder: "a", fence: 3, token: "t" };
    let guard = takeover_guard(read);
    let queued = takeover_guard(ReadClaim { status: "queued", ..read });
    assert(guard == Some(ClaimGuard { claim: read, member_bound: true }) && queued is None); // checks lifecycle_guard_rule with lifecycle_claims_client::a_takeover_compares_the_whole_claim in lifecycle_claims::a_takeover_replaces_only_the_claim_that_was_read
}

fn a_snapshot_keeps_what_was_absent() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let held = snapshot_guard("a", Some(4u64), Some("bb"));
    let free = snapshot_guard("a", None::<u64>, None);
    proof {
        let row = StoredSnapshot { status: "a"@, claim: Some(4u64), token: Some("bb"@) };
        let empty = StoredSnapshot { status: "a"@, claim: None::<u64>, token: None::<Seq<char>> };
        assert(snapshot_selected(held, row) && snapshot_selected(free, empty) && !snapshot_selected(held, StoredSnapshot { status: "bb"@, ..row }) && !snapshot_selected(held, StoredSnapshot { claim: Some(5u64), ..row }) && !snapshot_selected(held, StoredSnapshot { token: Some("a"@), ..row }) && !snapshot_selected(free, StoredSnapshot { claim: Some(4u64), ..empty }) && !snapshot_selected(free, StoredSnapshot { token: Some("a"@), ..empty })); // checks lifecycle_snapshot_rule with lifecycle_claims_client::a_snapshot_keeps_what_was_absent in lifecycle_claims::a_snapshot_matches_the_unchanged_claim
    }
}

fn a_claim_counts_attempts_and_fence() {
    let exact = claim_step(FenceSource::Exact(7));
    let imported = claim_step(FenceSource::Imported);
    proof {
        reveal_strlit("$attempts"); reveal_strlit("$op_lease.op_fence");
        let row = |attempts: Option<int>, fence: Option<int>| StoredCounters { count: |name: Seq<char>| if name == "$attempts"@ { attempts } else if name == "$op_lease.op_fence"@ { fence } else { None } };
        let (empty, behind, ahead) = (row(None, None), row(Some(4), Some(2)), row(Some(4), Some(9)));
        assert("$attempts"@ != "$op_lease.op_fence"@);
        assert(imported.status@ == "running"@ && stepped(exact, behind) == (5int, 8int) && stepped(imported, behind) == (5int, 5int) && stepped(imported, ahead) == (5int, 10int) && stepped(imported, empty) == (1int, 1int)); // checks lifecycle_step_rule with lifecycle_claims_client::a_claim_counts_attempts_and_fence in lifecycle_claims::a_claim_counts_attempts_and_fence
    }
}

}
