verus! {

pub open spec fn charge_row_rule(used: usize, next: usize, limit: usize, result: Option<usize>) -> bool {
    let total = used as int + next as int;
    match result {
        Some(charged) => charged as int == total && total <= limit,
        None => total > limit,
    }
}

pub open spec fn scan_progress_rule(end: bool, next: usize, limit: usize, result: ScanProgress) -> bool {
    match result {
        ScanProgress::Complete => end,
        ScanProgress::Continue => !end && next < limit,
        ScanProgress::Limit => !end && next >= limit,
    }
}

}
