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

pub open spec fn staged_batch_step<R>(input: BatchRow<R>, step: BatchStep<R>) -> bool {
    match input.kind {
        None => step is InvalidRow,
        Some(kind) => step matches BatchStep::Write { row, write }
            && row == input.row && staged_ordered_row_write(input.key, kind, write),
    }
}

pub open spec fn staged_batch_steps<R>(rows: Seq<BatchRow<R>>, steps: Seq<BatchStep<R>>) -> bool {
    steps.len() == rows.len()
        && forall |i: int| 0 <= i < rows.len() ==> staged_batch_step(rows[i], #[trigger] steps[i])
}

}
