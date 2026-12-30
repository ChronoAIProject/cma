use cma_runtime_wire::home_snapshot::HomeSnapshotObservation;
use cma_runtime_wire::home_snapshot_equality::{same_snapshot_export, same_snapshot_observation};
use cma_runtime_wire::home_snapshot_export::HomeSnapshotExportReceipt;
use vstd::prelude::*;

verus! {

pub fn check_observation(left: &HomeSnapshotObservation, right: &HomeSnapshotObservation) {
    let accepted = same_snapshot_observation(left, right);
    let ghost changed = left.receipt.capture_id@ != right.receipt.capture_id@
        || left.receipt.request_sha256@ != right.receipt.request_sha256@
        || left.receipt.snapshot_reference@ != right.receipt.snapshot_reference@
        || left.receipt.snapshot_generation@ != right.receipt.snapshot_generation@
        || left.ready != right.ready
        || match (&left.captured_at, &right.captured_at) {
            (None, None) => false,
            (Some(a), Some(b)) => a@ != b@,
            _ => true,
        };
    assert(accepted == !changed); // checks snapshot_observation_equal with check_observation in retained_checkpoint_equality::snapshot_observation_retains_each_field
    let same = same_snapshot_observation(left, left);
    assert(same);
}

pub fn check_retained_export(left: &HomeSnapshotExportReceipt, right: &HomeSnapshotExportReceipt) {
    let same = same_snapshot_export(left, right);
    let ghost header = (left.request_sha256@, left.archive_bytes, left.checkpoint.epoch,
        left.checkpoint.sha256@, left.checkpoint.object_reference@, left.checkpoint.writers);
    let ghost expected = (right.request_sha256@, right.archive_bytes, right.checkpoint.epoch,
        right.checkpoint.sha256@, right.checkpoint.object_reference@, right.checkpoint.writers);
    let ghost a = left.conversations@;
    let ghost b = right.conversations@;
    let ghost differs = exists |i: int| 0 <= i < a.len() && i < b.len() && {
        let l = #[trigger] a[i];
        let r = b[i];
        l.archive_sha256@ != r.archive_sha256@ || l.identity.conversation_id@ != r.identity.conversation_id@
            || l.identity.agent_id@ != r.identity.agent_id@
    };
    assert(same == (header == expected && a.len() == b.len() && !differs)); // checks snapshot_export_equal with check_retained_export in retained_checkpoint_equality::export_receipt_retains_every_ordered_field
    let exact = same_snapshot_export(left, left);
    assert(exact);
}

}
