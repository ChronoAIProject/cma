//! Exact comparisons of historical snapshot work metadata.
use crate::home_snapshot_job::{HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase};
use crate::home_snapshot_view::HomeSnapshotViewObservation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_snapshot_equality_spec.rs");

// Rule — Retain the complete restored volume identity and optional bound volume.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_view_equal(left, right)))]
pub fn same_snapshot_view(left: &HomeSnapshotViewObservation, right: &HomeSnapshotViewObservation) -> bool {
    left.receipt.request_sha256.as_str() == right.receipt.request_sha256.as_str()
        && left.receipt.volume_reference.as_str() == right.receipt.volume_reference.as_str()
        && left.receipt.volume_generation.as_str() == right.receipt.volume_generation.as_str()
        && match (&left.bound_volume, &right.bound_volume) {
            (Some(a), Some(b)) => a.as_str() == b.as_str(),
            (None, None) => true,
            _ => false,
        }
}

// Rule — Retain the exact job receipt, view and original phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_job_equal(left, right)))]
pub fn same_snapshot_job(left: &HomeSnapshotExportJobObservation, right: &HomeSnapshotExportJobObservation) -> bool {
    use HomeSnapshotExportJobPhase::{Exporting, Failed, Pending, Ready};
    left.receipt.request_sha256.as_str() == right.receipt.request_sha256.as_str()
        && left.receipt.pod_reference.as_str() == right.receipt.pod_reference.as_str()
        && left.receipt.pod_generation.as_str() == right.receipt.pod_generation.as_str()
        && same_snapshot_view(&left.view, &right.view)
        && matches!(
            (left.phase, right.phase),
            (Pending, Pending) | (Exporting, Exporting) | (Ready, Ready) | (Failed, Failed)
        )
}
