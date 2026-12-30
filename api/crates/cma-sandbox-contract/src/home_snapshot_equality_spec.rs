verus! {

pub open spec fn snapshot_view_equal(left: &HomeSnapshotViewObservation, right: &HomeSnapshotViewObservation) -> bool {
    &&& (left.receipt.request_sha256@, left.receipt.volume_reference@, left.receipt.volume_generation@)
        == (right.receipt.request_sha256@, right.receipt.volume_reference@, right.receipt.volume_generation@)
    &&& match (&left.bound_volume, &right.bound_volume) {
        (Some(a), Some(b)) => a@ == b@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn snapshot_job_equal(left: &HomeSnapshotExportJobObservation, right: &HomeSnapshotExportJobObservation) -> bool {
    &&& snapshot_view_equal(&left.view, &right.view)
    &&& (left.phase, left.receipt.request_sha256@, left.receipt.pod_reference@, left.receipt.pod_generation@)
        == (right.phase, right.receipt.request_sha256@, right.receipt.pod_reference@, right.receipt.pod_generation@)
}

}
