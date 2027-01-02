use cma_core_store::agent_log_storage::scan_options::{cursor_mode, CursorMode, ScanOptions};
use vstd::prelude::*;

verus! {

pub fn scan_overrides_only_tighten_the_original_limits() {
    let admitted = ScanOptions { snapshot: true, raw_batches: false, limits: (12, 25) }
        .with_limits(9, 48);
    let reversed = ScanOptions { snapshot: false, raw_batches: true, limits: (12, 25) }
        .with_limits(18, 16);
    let ghost exact = admitted.limits == (9, 25) && admitted.snapshot && !admitted.raw_batches
        && reversed.limits == (12, 16) && !reversed.snapshot && reversed.raw_batches;
    assert(exact); // checks legacy_scan_limit_intersection with agent_log_scan_options_client::scan_overrides_only_tighten_the_original_limits in agent_log_strand_c::legacy_scan_limits_respect_original_bounds
}

pub fn raw_delivery_uses_borrowed_batches() {
    let raw = cursor_mode(true);
    let owned = cursor_mode(false);
    assert(raw is BorrowedBatch && owned is OwnedDocument); // checks legacy_scan_cursor_mode with agent_log_scan_options_client::raw_delivery_uses_borrowed_batches in agent_log_strand_c::legacy_scan_limits_respect_original_bounds
}

}
