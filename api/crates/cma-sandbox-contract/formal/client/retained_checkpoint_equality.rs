use cma_sandbox_contract::home_snapshot_equality::{same_snapshot_job, same_snapshot_view};
use cma_sandbox_contract::home_snapshot_job::HomeSnapshotExportJobObservation;
use cma_sandbox_contract::home_snapshot_view::HomeSnapshotViewObservation;

verus! {

spec fn view_differs(left: &HomeSnapshotViewObservation, right: &HomeSnapshotViewObservation) -> bool {
    left.receipt.request_sha256@ != right.receipt.request_sha256@
        || left.receipt.volume_reference@ != right.receipt.volume_reference@
        || left.receipt.volume_generation@ != right.receipt.volume_generation@
        || match (&left.bound_volume, &right.bound_volume) {
            (None, None) => false,
            (Some(a), Some(b)) => a@ != b@,
            _ => true,
        }
}

pub fn check_snapshot_view(left: &HomeSnapshotViewObservation, right: &HomeSnapshotViewObservation) {
    let same = same_snapshot_view(left, right);
    assert(same == !view_differs(left, right)); // checks snapshot_view_equal with check_snapshot_view in boundary::retained_checkpoint_equality::view_matches_only_the_original_observation
    let reflexive = same_snapshot_view(left, left);
    assert(reflexive);
}

pub fn check_snapshot_job(left: &HomeSnapshotExportJobObservation, right: &HomeSnapshotExportJobObservation) {
    let same = same_snapshot_job(left, right);
    let ghost difference = left.receipt.request_sha256@ != right.receipt.request_sha256@
        || left.receipt.pod_reference@ != right.receipt.pod_reference@
        || left.receipt.pod_generation@ != right.receipt.pod_generation@
        || left.phase != right.phase || view_differs(&left.view, &right.view);
    assert(same == !difference); // checks snapshot_job_equal with check_snapshot_job in boundary::retained_checkpoint_equality::job_matches_only_the_original_observation
    let reflexive = same_snapshot_job(left, left);
    assert(reflexive);
}

}
