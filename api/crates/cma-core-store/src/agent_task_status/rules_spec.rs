verus! {

pub open spec fn task_evidence_needed_rule(status: AgentStatus, activity: bool, needed: bool) -> bool {
    needed == (activity || status is Ready)
}

pub open spec fn task_gap_range_rule(latest: Option<LatestEvent>, head: u64, range: Option<GapRange>) -> bool {
    match range {
        Some(range) => latest matches Some(event) && event.sequence <= head
            && event.completed == Some(range.after) && event.sequence == range.before,
        None => !(latest matches Some(event) && event.sequence <= head && event.completed is Some),
    }
}

pub open spec fn task_column_rule(size: EvidenceSize, read: RowRead) -> bool {
    match read {
        RowRead::Decode => size is Absent || size is Fits,
        RowRead::Sequential => size is Large,
        RowRead::Refuse => size is Unreadable,
    }
}

pub open spec fn task_row_read_rule(
    latest: EvidenceSize, gap: EvidenceSize, pending: EvidenceSize, read: RowRead,
) -> bool {
    if !(latest is Absent || latest is Fits) { task_column_rule(latest, read) }
    else if !(gap is Absent || gap is Fits) { task_column_rule(gap, read) }
    else { task_column_rule(pending, read) }
}

pub open spec fn selected_task_entry_rule(asked: &str, stored: &str, sequence: u64, event: TaskEvent, gap: Option<GapRange>, kept: bool) -> bool {
    kept <==> (asked@ == stored@ && match gap {
        None => event is Created || event is Started || event is Completed || event is Failed || event is Interrupted || event is Gap,
        Some(range) => event is Gap && range.after < sequence < range.before,
    })
}

pub open spec fn task_history_order_rule(order: i32) -> bool {
    order == -1
}

}
