verus! {

pub open spec fn staged_insertion_plan(
    rows: usize, used: usize, previous: Option<usize>, id: &str, size: usize,
    plan: Option<BatchInsertion>,
) -> bool {
    match plan {
        Some(insert) => crate::agent_log_reader_rules::staged_batch_capacity(rows, used, previous, size, Some(insert.batch_bytes))
            && insert.row_key@ == id@ && insert.row_bytes == size,
        None => crate::agent_log_reader_rules::staged_batch_capacity(rows, used, previous, size, None),
    }
}

pub open spec fn staged_ordered_row_write<K>(key: K, kind: &str, plan: BatchWrite<K>) -> bool {
    match plan {
        BatchWrite::Insert => kind@ == "output_change"@,
        BatchWrite::Replace { filter, upsert } => kind@ != "output_change"@
            && filter.0@ == "_id"@ && filter.1 == key && upsert,
    }
}

}
