use crate::home_snapshot_export::HomeSnapshotExportConversation;

verus! {

pub open spec fn snapshot_observation_equal(left: &HomeSnapshotObservation, right: &HomeSnapshotObservation) -> bool {
    &&& left.ready == right.ready
    &&& left.receipt.capture_id@ == right.receipt.capture_id@
    &&& left.receipt.snapshot_generation@ == right.receipt.snapshot_generation@
    &&& left.receipt.snapshot_reference@ == right.receipt.snapshot_reference@
    &&& left.receipt.request_sha256@ == right.receipt.request_sha256@
    &&& match (&left.captured_at, &right.captured_at) {
        (Some(a), Some(b)) => a@ == b@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn retained_conversation_equal(a: HomeSnapshotExportConversation, b: HomeSnapshotExportConversation) -> bool {
    (a.identity.agent_id@, a.identity.conversation_id@, a.archive_sha256@)
        == (b.identity.agent_id@, b.identity.conversation_id@, b.archive_sha256@)
}

pub open spec fn snapshot_export_equal(left: &HomeSnapshotExportReceipt, right: &HomeSnapshotExportReceipt) -> bool {
    &&& left.archive_bytes == right.archive_bytes
    &&& left.request_sha256@ == right.request_sha256@
    &&& left.checkpoint.epoch == right.checkpoint.epoch
    &&& left.checkpoint.object_reference@ == right.checkpoint.object_reference@
    &&& left.checkpoint.sha256@ == right.checkpoint.sha256@
    &&& left.checkpoint.writers == right.checkpoint.writers
    &&& left.conversations@.len() == right.conversations@.len()
    &&& forall |i: int| 0 <= i < left.conversations@.len() ==>
            retained_conversation_equal(#[trigger] left.conversations@[i], right.conversations@[i])
}

}
