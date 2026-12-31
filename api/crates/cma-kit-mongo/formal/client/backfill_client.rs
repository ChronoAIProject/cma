use cma_kit_mongo::{
    checkpoints::{checkpoint_action, checkpoint_complete, checkpoint_counts_valid, count_sum_from},
    snapshot_read::{snapshot_batch_valid, snapshot_expired},
};

verus! {

pub fn check_checkpoint_action(revision: i64, expected: i64, finished: bool) {
    let action = checkpoint_action(revision, expected, finished);
    assert(action is Advance ==> !finished && revision == expected);
    let current = checkpoint_action(8, 8, false);
    let stale = checkpoint_action(9, 8, false);
    let future = checkpoint_action(8, 9, false);
    let finished = checkpoint_action(8, 9, true);
    assert(current is Advance && stale is Reuse && future is Conflict && finished is Reuse); // checks checkpoint_action_rule as backfill-revision with check_checkpoint_action in backfill::checkpoint_revision_distinguishes_retry_conflict_and_finished
    assert(action is Conflict ==> revision < expected);
}

pub fn check_checkpoint_counts() {
    let counts: &[i64] = &[2, 3];
    let negative: &[i64] = &[4, -1];
    proof {
        reveal_with_fuel(count_sum_from, 4);
        assert(counts@.len() == 2 && counts@[0] == 2 && counts@[1] == 3);
        assert(negative@.len() == 2 && negative@[1] == -1);
        assert forall|i: int| 0 <= i < counts@.len() implies #[trigger] counts@[i] >= 0 by {};
        assert(count_sum_from(counts@, 0) == 5);
    }
    let exact = checkpoint_counts_valid(counts, 5);
    let wrong = checkpoint_counts_valid(counts, 6);
    let offset = checkpoint_counts_valid(negative, 3);
    assert(exact && !wrong && !offset); // checks checkpoint_counts_rule as backfill-counts with check_checkpoint_counts in backfill::checkpoint_totals_require_nonnegative_exact_counts
}

pub fn check_checkpoint_completion(finished: bool, pending: i64, errors: i64) {
    let result = checkpoint_complete(finished, pending, errors, 0, None);
    assert(result ==> finished && pending == 0 && errors == 0);
    let complete = checkpoint_complete(true, 0, 0, 0, Some(true));
    let optional = checkpoint_complete(true, 0, 0, 0, None);
    let blocked = checkpoint_complete(true, 0, 0, 0, Some(false));
    let unfinished = checkpoint_complete(false, 0, 0, 0, Some(true));
    let missing = checkpoint_complete(true, 0, 0, 1, None);
    assert(complete && optional && !blocked && !unfinished && !missing); // checks checkpoint_completion_rule as backfill-completion with check_checkpoint_completion in backfill::checkpoint_completion_requires_every_condition
}

pub fn check_snapshot_batch(cursor: Option<i64>, rows: usize, limit: i64) {
    let admitted = snapshot_batch_valid(cursor, rows, limit);
    assert(admitted ==> cursor == Some(0i64) && rows as int <= limit as int);
    let full = snapshot_batch_valid(Some(0), 12, 12);
    let excess = snapshot_batch_valid(Some(0), 13, 12);
    let open = snapshot_batch_valid(Some(1), 0, 12);
    let missing = snapshot_batch_valid(None, 0, 12);
    assert(full && !excess && !open && !missing); // checks snapshot_batch_rule as backfill-batch with check_snapshot_batch in backfill::snapshot_batch_checks_cursor_shape_bound_and_documents
}

pub fn check_snapshot_expiry(command_code: Option<i32>) {
    let actual = snapshot_expired(command_code);
    let expired = snapshot_expired(Some(239));
    let snapshot_unavailable = snapshot_expired(Some(246));
    let change_stream_history_lost = snapshot_expired(Some(286));
    let absent = snapshot_expired(None);
    assert(actual == (command_code == Some(239i32)) && expired && !snapshot_unavailable && !change_stream_history_lost && !absent); // checks snapshot_expiry_rule as backfill-expiry with check_snapshot_expiry in backfill::snapshot_expiry_uses_only_the_command_code
}

pub fn check_snapshot_page_plan(cursor: Option<i64>) {
    use cma_kit_mongo::snapshot_read::snapshot_page_plan;
    let actual = snapshot_page_plan(cursor);
    let first = snapshot_page_plan::<i64>(None);
    let next = snapshot_page_plan(Some(18i64));
    let ghost order = actual.sort == ("sort", "_id", 1) && actual.hint == ("hint", "_id", 1);
    let ghost bounds = actual.resume == match cursor {
        Some(value) => Some(("min", value, "skip", 1)),
        None => None,
    };
    assert(order && bounds && first.resume is None && next.resume == Some(("min", 18i64, "skip", 1i64))); // checks snapshot_page_rule as snapshot-page-plan with check_snapshot_page_plan in backfill::snapshot_page_pins_time_and_preserves_opaque_cursor
}

pub fn check_snapshot_find_plan(collection: &str, count: i64, time: u64) {
    use cma_kit_mongo::snapshot_read::snapshot_find_plan;
    let actual = snapshot_find_plan(collection, count, time);
    let sample = snapshot_find_plan("other", 7, 29u64);
    let ghost options = actual.collection == ("find", collection) && actual.filter == "filter"
        && actual.limit == ("limit", count) && actual.batch == ("batchSize", count)
        && actual.single_batch == ("singleBatch", true) && actual.deadline == ("maxTimeMS", 5000);
    assert(options && actual.snapshot == ("readConcern", "level", "snapshot", "atClusterTime", time) && sample.collection == ("find", "other") && sample.batch == ("batchSize", 7) && sample.snapshot.4 == 29); // checks snapshot_find_rule as snapshot-find-plan with check_snapshot_find_plan in backfill::snapshot_batch_checks_cursor_shape_bound_and_documents
}

}
