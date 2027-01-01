verus! {

pub open spec fn retirement_tail_read_rule(head: u64, rows: usize, route: TailRead) -> bool {
    &&& (route is Empty) <==> (head == 0 && rows == 0)
    &&& (route is Single) <==> (head > 0 && rows == 1)
}

pub open spec fn retirement_tail_digest_rule(stored: Seq<u8>, actual: Seq<u8>, valid: bool) -> bool {
    valid <==> stored == actual
}

pub open spec fn retirement_tail_header_rule(
    row: Option<&str>, agent: Option<&str>, expected_row: &str, expected_agent: &str, valid: bool,
) -> bool {
    valid <==> ((row matches Some(actual_row) && actual_row@ == expected_row@)
        && (agent matches Some(actual_agent) && actual_agent@ == expected_agent@))
}

pub open spec fn retirement_tail_entry_rule(
    agent: &str, sequence: u64, expected_agent: &str, head: u64, valid: bool,
) -> bool {
    valid <==> ((agent@, sequence) == (expected_agent@, head))
}

pub open spec fn retirement_append_entry_rule(
    agent: &str, expected_agent: &str, head: u64, offset: u64, sequence: u64, valid: bool,
) -> bool {
    valid <==> (agent@ == expected_agent@ && sequence as int == head as int + offset as int + 1)
}

pub open spec fn retirement_append_bytes_rule(
    pending: usize, document: usize, total: Option<usize>,
) -> bool {
    total == if document <= 16 * 1024 * 1024 && pending as int + document as int <= usize::MAX {
        Some((pending as int + document as int) as usize)
    } else {
        None
    }
}

pub open spec fn retirement_append_totals_rule(
    head: u64, count: u64, bytes: usize, pending: usize,
    max_entries: u64, max_bytes: usize, checkpoint: u64,
    result: Result<AppendTotals, AppendRefusal>,
) -> bool {
    let final_head = head as int + count as int;
    let final_bytes = bytes as int + pending as int;
    &&& (result == Err(AppendRefusal::Sequence)) <==> final_head > u64::MAX
    &&& (result == Err(AppendRefusal::Capacity)) <==>
        (final_head <= u64::MAX && (final_head > max_entries || final_bytes > max_bytes))
    &&& (result == Err(AppendRefusal::Checkpoint)) <==>
        (final_head <= max_entries && final_bytes <= max_bytes && checkpoint != final_head)
    &&& (result is Ok) <==>
        (final_head <= max_entries && final_bytes <= max_bytes && checkpoint == final_head)
    &&& result matches Ok(totals) ==> {
        &&& totals.head == final_head
        &&& totals.bytes == final_bytes
    }
}

pub open spec fn retirement_tail_row_rule(header: bool, entry: Option<bool>, valid: bool) -> bool {
    valid <==> header && entry == Some(true)
}

}
