verus! {

pub open spec fn deliverable_revision_cursor_result(requested: u64, cursor: Option<u64>) -> bool {
    match cursor {
        Some(after) => after as int + 1 == requested as int,
        None => requested == 0,
    }
}

pub open spec fn no_deliverable_revision(rows: Seq<DocumentRevision>, requested: u64, end: int) -> bool {
    forall|index: int| 0 <= index < end ==> (#[trigger] rows[index]).revision != requested
}

pub open spec fn deliverable_revision_index_result(
    rows: Seq<DocumentRevision>,
    requested: u64,
    result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < rows.len() && rows[index as int].revision == requested
            && no_deliverable_revision(rows, requested, index as int),
        None => no_deliverable_revision(rows, requested, rows.len() as int),
    }
}

pub open spec fn deliverable_file_read_limit_result(recorded_size: u64, limit: u64) -> bool {
    limit >= 1 && limit >= recorded_size && (limit == 1 || limit == recorded_size)
}

pub open spec fn deliverable_receipt_path_result(requested: &str, received: &str, result: bool) -> bool {
    result == (received@ == requested@)
}

}
