#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_checks_spec.rs");

// Rule — Require the bound request digest and epoch, resumed writers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_export_header_rule(
    observed_request, expected_request, observed_epoch, expected_epoch, resumed
)))]
pub fn snapshot_export_header_matches(
    observed_request: &str,
    expected_request: &str,
    observed_epoch: u64,
    expected_epoch: u64,
    resumed: bool,
) -> bool {
    observed_request == expected_request && observed_epoch == expected_epoch && resumed
}

// Rule — Admit nonempty export archives of at most 17 GiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_archive_size_rule(archive_bytes)))]
pub fn snapshot_archive_size_valid(archive_bytes: u64) -> bool {
    archive_bytes != 0 && archive_bytes <= 17 * 1024 * 1024 * 1024
}
