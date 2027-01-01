#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_export_transfer_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures export_read_limit_rule(maximum, probe)))]
pub fn export_read_limit(maximum: u64) -> Option<u64> {
    maximum.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures export_receipt_fits_rule(length, maximum, fits)))]
pub fn export_receipt_fits(length: u64, maximum: u64) -> bool {
    length <= maximum
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures export_archive_advance_rule(total, chunk, size, next)))]
pub fn export_archive_advance(total: u64, chunk: u64, size: u64) -> Option<u64> {
    let Some(next) = total.checked_add(chunk) else {
        return None;
    };
    if next <= size {
        Some(next)
    } else {
        None
    }
}

// Kubernetes v1.32.0 staging/src/k8s.io/apimachinery/pkg/apis/meta/v1/types.go defines StatusSuccess.
#[cfg_attr(verus_keep_ghost, verus_spec(success => ensures export_exec_status_rule(status, success)))]
pub fn export_exec_succeeded(status: Option<&str>) -> bool {
    status == Some("Success")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportArchiveIdentity<'a> {
    pub object_reference: &'a str,
    pub sha256: &'a str,
    pub size_bytes: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_archive_identity_rule(expected, actual, matches)))]
pub fn export_archive_identity_matches(
    expected: ExportArchiveIdentity<'_>,
    actual: ExportArchiveIdentity<'_>,
) -> bool {
    expected.object_reference == actual.object_reference
        && expected.sha256 == actual.sha256
        && expected.size_bytes == actual.size_bytes
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_archive_size_rule(observed, expected, matches)))]
pub fn export_archive_size_matches(observed: u64, expected: u64) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_archive_digest_rule(observed, expected, matches)))]
pub fn export_archive_digest_matches(observed: &str, expected: &str) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures export_archive_source_ready_rule(phase, volume, ready)))]
pub fn export_archive_source_ready(phase: u8, volume: Option<&str>) -> bool {
    phase == 2 && volume.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(eof => ensures export_archive_eof_rule(observed, eof)))]
pub fn export_archive_eof(observed: usize) -> bool {
    observed == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ExportLifecycle {
    Pending,
    Exporting,
    Ready,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_lifecycle_tag_rule(phase, result)))]
pub fn export_lifecycle_tag(phase: ExportLifecycle) -> u8 {
    match phase {
        ExportLifecycle::Pending => 0,
        ExportLifecycle::Exporting => 1,
        ExportLifecycle::Ready => 2,
        ExportLifecycle::Failed => 3,
    }
}
