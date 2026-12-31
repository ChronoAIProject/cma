verus! {

pub open spec fn snapshot_batch_rule(
    cursor_id: Option<i64>, rows: usize, limit: i64, valid: bool,
) -> bool {
    valid == (cursor_id == Some(0i64) && rows as int <= limit as int)
}

pub open spec fn snapshot_expiry_rule(command_code: Option<i32>, expired: bool) -> bool {
    expired == (command_code == Some(239i32))
}

pub open spec fn snapshot_page_rule<T>(cursor: Option<T>, plan: SnapshotPage<T>) -> bool {
    &&& plan.sort == ("sort", "_id", 1)
    &&& plan.hint == ("hint", "_id", 1)
    &&& match cursor {
        Some(bound) => plan.resume == Some(("min", bound, "skip", 1)),
        None => plan.resume is None,
    }
}

pub open spec fn snapshot_find_rule<T>(
    collection: &str, limit: i64, time: T, plan: SnapshotFind<'_, T>,
) -> bool {
    &&& plan.collection == ("find", collection)
    &&& plan.filter == "filter"
    &&& plan.limit == ("limit", limit)
    &&& plan.batch == ("batchSize", limit)
    &&& plan.single_batch == ("singleBatch", true)
    &&& plan.deadline == ("maxTimeMS", 5000)
    &&& plan.snapshot == ("readConcern", "level", "snapshot", "atClusterTime", time)
}

} // verus!
