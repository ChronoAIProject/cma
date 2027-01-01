use cma_core_store::checkpoint_tombstone::*;
use vstd::prelude::*;

verus! {

fn check_checkpoint_tombstone_schedule(attempts: i64, next_ms: Option<i64>, fence_ms: Option<i64>) {
    let valid = checkpoint_tombstone_schedule_valid(attempts, next_ms, fence_ms);
    let retry = checkpoint_tombstone_schedule_valid(0, Some(1), None);
    let fenced = checkpoint_tombstone_schedule_valid(20, None, Some(1));
    let ambiguous = checkpoint_tombstone_schedule_valid(0, Some(1), Some(1));
    let missing = checkpoint_tombstone_schedule_valid(0, None, None);
    assert(retry && fenced && !ambiguous && !missing && (valid ==> 0 <= attempts <= 20)); // checks checkpoint_tombstone_schedule_rule with check_checkpoint_tombstone_schedule in checkpoint_tombstone::checkpoint_tombstone_needs_one_positive_timestamp
}

fn check_checkpoint_tombstone_attempt(attempts: i64) {
    let next = checkpoint_tombstone_next_attempt(attempts);
    let advances = checkpoint_tombstone_next_attempt(18);
    let stays = checkpoint_tombstone_next_attempt(20);
    assert(next <= 20 && advances == 19 && stays == 20); // checks checkpoint_tombstone_attempt_rule with check_checkpoint_tombstone_attempt in checkpoint_tombstone::checkpoint_retry_count_stops_at_twenty
}

fn check_checkpoint_tombstone_retry_time(now_ms: i64, attempts: i64) {
    let next = checkpoint_tombstone_retry_time(now_ms, attempts);
    let first = checkpoint_tombstone_retry_time(1_000, 0);
    let capped = checkpoint_tombstone_retry_time(1_000, 6);
    let saturated = checkpoint_tombstone_retry_time(i64::MAX - 1, 1);
    assert(now_ms <= next && first == 61_000 && capped == 3_601_000 && saturated == i64::MAX); // checks checkpoint_tombstone_retry_time_rule with check_checkpoint_tombstone_retry_time in checkpoint_tombstone::checkpoint_retry_delays_match_the_original_backoff
}

fn check_checkpoint_tombstone_id(id: &[u8])
    requires id@.len() == 36, id@[0] == b'c', id@[1] == b'p', id@[2] == b'a', id@[3] == b'_',
        forall |i: int| 4 <= i < 36 ==> #[trigger] id@[i] == b'a',
{
    let valid = checkpoint_tombstone_id_valid(id);
    let short = checkpoint_tombstone_id_valid(&[b'c', b'p', b'a', b'_']);
    assert(valid && !short); // checks checkpoint_tombstone_id_rule with check_checkpoint_tombstone_id in checkpoint_tombstone::checkpoint_tombstone_id_preserves_the_original_grammar
}

fn check_checkpoint_tombstone_key(base: &str, id: &str) {
    let exact = checkpoint_tombstone_key_matches("cpa_a.cma", "cpa_a");
    let wrong = checkpoint_tombstone_key_matches("cpa_b.cma", "cpa_a");
    let matches = checkpoint_tombstone_key_matches(base, id);
    proof! {
        reveal_strlit("cpa_a.cma");
        reveal_strlit("cpa_b.cma");
        reveal_strlit("cpa_a");
        reveal_strlit(".cma");
        assert("cpa_a.cma"@ =~= "cpa_a"@ + ".cma"@);
        assert("cpa_b.cma"@[4] != ("cpa_a"@ + ".cma"@)[4]);
    }
    assert(exact && !wrong && (matches ==> base@ == id@ + ".cma"@)); // checks checkpoint_tombstone_key_rule with check_checkpoint_tombstone_key in checkpoint_tombstone::object_base_must_name_the_exact_checkpoint
}

fn check_checkpoint_tombstone_reconciliation(manifest_absent: bool, retained: Option<&str>, expected: &str) {
    let reconciled = checkpoint_tombstone_reconciled(manifest_absent, retained, expected);
    let exact = checkpoint_tombstone_reconciled(true, Some("kept"), "kept");
    let present = checkpoint_tombstone_reconciled(false, Some("kept"), "kept");
    let missing = checkpoint_tombstone_reconciled(true, None, "kept");
    let other = checkpoint_tombstone_reconciled(true, Some("other"), "kept");
    proof! {
        reveal_strlit("kept");
        reveal_strlit("other");
    }
    assert(exact && !present && !missing && !other && (reconciled ==> manifest_absent && retained is Some && retained->Some_0@ == expected@)); // checks checkpoint_tombstone_reconciliation_rule with check_checkpoint_tombstone_reconciliation in checkpoint_tombstone::reconciliation_requires_absence_and_the_exact_retained_key
}


fn check_checkpoint_tombstone_manifest_removed(deleted: u64) {
    let accepted = checkpoint_tombstone_manifest_removed(deleted);
    let exact = checkpoint_tombstone_manifest_removed(1);
    let absent = checkpoint_tombstone_manifest_removed(0);
    let many = checkpoint_tombstone_manifest_removed(2);
    assert((accepted ==> deleted == 1) && exact && !absent && !many); // checks checkpoint_tombstone_manifest_removed_rule with check_checkpoint_tombstone_manifest_removed in checkpoint_tombstone::admission_requires_exactly_one_manifest_removal
}

fn check_checkpoint_tombstone_archive_hold() {
    let unheld = checkpoint_tombstone_may_finalize(Ok::<bool, u64>(false));
    let held = checkpoint_tombstone_may_finalize(Ok::<bool, u64>(true));
    let failed = checkpoint_tombstone_may_finalize(Err::<bool, u64>(7));
    assert(unheld == Ok(true) && held == Ok(false) && failed == Err(7)); // checks checkpoint_tombstone_archive_hold_rule with check_checkpoint_tombstone_archive_hold in checkpoint_tombstone::only_unheld_archive_allows_finalization
}

fn check_checkpoint_tombstone_finalization(reply: &Result<bool, u64>) {
    let accepted = checkpoint_tombstone_finalization_confirmed(reply);
    let confirmed = checkpoint_tombstone_finalization_confirmed(&Ok::<bool, u64>(true));
    let incomplete = checkpoint_tombstone_finalization_confirmed(&Ok::<bool, u64>(false));
    let failed = checkpoint_tombstone_finalization_confirmed(&Err::<bool, u64>(1));
    assert((accepted ==> (*reply) is Ok && (*reply)->Ok_0) && confirmed && !incomplete && !failed); // checks checkpoint_tombstone_finalization_rule with check_checkpoint_tombstone_finalization in checkpoint_tombstone::only_storage_confirmation_retires_the_schedule
}


fn check_checkpoint_tombstone_schema(version: i64) {
    let matches = checkpoint_tombstone_schema_valid(version);
    let current = checkpoint_tombstone_schema_valid(1);
    let foreign = checkpoint_tombstone_schema_valid(2);
    assert((matches ==> version == 1) && current && !foreign); // checks checkpoint_tombstone_schema_rule with check_checkpoint_tombstone_schema in checkpoint_tombstone::schema_requires_the_original_version
}

fn check_checkpoint_tombstone_object_name(key: &[u8], good: &[u8])
    requires
        good@.len() == 81,
        good@[80] == b'/',
        forall |i: int| 0 <= i < 16 ==> #[trigger] good@[i] == (b"cma/checkpoints/"@)[i],
        forall |i: int| 16 <= i < 80 ==> #[trigger] good@[i] == b'a',
{
    let location = checkpoint_tombstone_object_name_offset(key);
    let expected = checkpoint_tombstone_object_name_offset(good);
    let rejected = checkpoint_tombstone_object_name_offset(b"cma/checkpoints/");
    proof {
        assert forall |i: int| 0 <= i < 64 implies
            cma_core_store::rules::lower_hex_digit(#[trigger] good@.subrange(16, 80)[i]) by {
            assert(good@.subrange(16, 80)[i] == good@[i + 16]);
        }
        assert(cma_core_store::rules::lower_hex_rule(good@.subrange(16, 80), true));
    }
    assert(expected == Some(81) && rejected is None && (location is Some ==> key@.len() > 80 && key@[80] == b'/')); // checks checkpoint_tombstone_object_name_rule with check_checkpoint_tombstone_object_name in checkpoint_tombstone::names_start_after_the_exact_namespace_and_owner
}

fn check_due_tombstones(now: i64) {
    let page = due_tombstones(now);
    assert(page.field@ == "next_attempt_at"@ && page.comparison@ == "$lte"@ && page.through == now && page.order@[0].0@ == "next_attempt_at"@ && page.order@[0].1 == 1 && page.order@[1].0@ == "_id"@ && page.order@[1].1 == 1 && page.limit == 64); // checks due_tombstones_rule with check_due_tombstones in checkpoint_tombstone::cleanup_page_and_settlement_name_only_the_due_observed_row
}

fn check_tombstone_settlement(id: &str, key: &str, attempts: i64, retry: Option<i64>, now: i64) {
    let settlement = tombstone_settlement(id, key, attempts, retry, now);
    assert(settlement.id.0@ == "_id"@ && settlement.id.1@ == id@ && settlement.object_key.0@ == "object_key"@ && settlement.object_key.1@ == key@ && settlement.attempts.0@ == "attempts"@ && settlement.attempts.1 == attempts && settlement.retry.0@ == "next_attempt_at"@ && settlement.retry.1 == retry && settlement.fence.0@ == "deletion_fenced_at"@ && settlement.fence.1 == now && settlement.cleared@ == "next_attempt_at"@); // checks tombstone_settlement_rule with check_tombstone_settlement in checkpoint_tombstone::cleanup_page_and_settlement_name_only_the_due_observed_row
}

fn check_checkpoint_tombstone_accepted(id: &str, key: &[u8], base: &'static str, foreign: &'static str)
    requires base@ == id@ + ".cma"@, foreign@ != id@ + ".cma"@,
{
    let named = checkpoint_tombstone_id_valid(id.as_bytes());
    let offset = checkpoint_tombstone_object_name_offset(key);
    let own = checkpoint_tombstone_accepted(1, id, key, |offset: usize| -> (r: Option<&'static str>) ensures r == Some(base) { Some(base) }, 0, Some(1), None);
    let schema = checkpoint_tombstone_accepted(2, id, key, |offset: usize| -> (r: Option<&'static str>) ensures r == Some(base) { Some(base) }, 0, Some(1), None);
    let other = checkpoint_tombstone_accepted(1, id, key, |offset: usize| -> (r: Option<&'static str>) ensures r == Some(foreign) { Some(foreign) }, 0, Some(1), None);
    let unnamed = checkpoint_tombstone_accepted(1, id, key, |offset: usize| -> (r: Option<&'static str>) ensures r is None { None }, 0, Some(1), None);
    let twice = checkpoint_tombstone_accepted(1, id, key, |offset: usize| -> (r: Option<&'static str>) ensures r == Some(base) { Some(base) }, 0, Some(1), Some(1));
    assert(own == (named && offset is Some) && !schema && !other && !unnamed && !twice); // checks checkpoint_tombstone_accepted_rule with checkpoint_tombstone_client::check_checkpoint_tombstone_accepted in checkpoint_tombstone::a_stored_tombstone_needs_its_schema_its_own_key_and_one_schedule
}

fn a_vague_object_name_is_no_answer(id: &str, key: &[u8], base: &'static str) {
    let vague = |offset: usize| -> (r: Option<&'static str>) ensures r is Some || r is None { None };
    assert(vague.ensures((81usize,), Some(base)) && vague.ensures((81usize,), None));
    assert(!single_base_answer(vague));
    let unread = checkpoint_tombstone_accepted(2, id, key, vague, 0, Some(1), None);
    assert(!unread);
}

/// The same stored row has one answer.
proof fn a_tombstone_has_one_answer<'a, B: FnOnce(usize) -> Option<&'a str>>(
    version: i64, id: &str, key: &[u8], base: B, attempts: i64, next_ms: Option<i64>, fence_ms: Option<i64>, one: bool, other: bool,
)
    requires
        checkpoint_tombstone_named(version, id, key) ==> single_base_answer(base),
        checkpoint_tombstone_accepted_rule(version, id, key, base, attempts, next_ms, fence_ms, one),
        checkpoint_tombstone_accepted_rule(version, id, key, base, attempts, next_ms, fence_ms, other),
    ensures
        one == other,
{
}

}
