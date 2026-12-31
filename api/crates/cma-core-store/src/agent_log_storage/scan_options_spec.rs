verus! {

pub open spec fn legacy_scan_limit_intersection(
    options: ScanOptions, entries: u64, bytes: usize, result: ScanOptions,
) -> bool {
    &&& result.snapshot == options.snapshot
    &&& result.raw_batches == options.raw_batches
    &&& result.limits.0 <= options.limits.0
    &&& result.limits.0 <= entries
    &&& (result.limits.0 == options.limits.0 || result.limits.0 == entries)
    &&& result.limits.1 <= options.limits.1
    &&& result.limits.1 <= bytes
    &&& (result.limits.1 == options.limits.1 || result.limits.1 == bytes)
}

pub open spec fn legacy_scan_cursor_mode(raw_batches: bool, mode: CursorMode) -> bool {
    (mode is BorrowedBatch) <==> raw_batches
}

}
