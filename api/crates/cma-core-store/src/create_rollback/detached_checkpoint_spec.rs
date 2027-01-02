use cma_operation_runner::fenced_timeout::provision_sandbox_rules::provision_checkpoint_member_match;
use layer3_adapter::agent_sandbox::{retained_cleanup_observation_equal, same_native_claim_sequences};
use layer3_adapter::{prepared_volume_receipt_equal, volume_request_equal};

verus! {

pub open spec fn detached_home_observation_equal(
    left: &DetachedHomeObservation<'_>, right: &DetachedHomeObservation<'_>,
) -> bool {
    &&& (left.claim_name@, left.claim_uid@, left.sandbox_name@, left.sandbox_uid@,
         left.pvc_name@, left.pvc_uid@, left.pool_id@, left.image@)
        == (right.claim_name@, right.claim_uid@, right.sandbox_name@, right.sandbox_uid@,
            right.pvc_name@, right.pvc_uid@, right.pool_id@, right.image@)
    &&& volume_request_equal(left.attachment_request, right.attachment_request)
    &&& prepared_volume_receipt_equal(&left.attachment_receipt, &right.attachment_receipt)
    &&& prepared_volume_receipt_equal(&left.receipt, &right.receipt)
}

pub open spec fn detached_home_views_result(
    expected: &DetachedHomeObservation<'_>, observed: &DetachedHomeObservation<'_>, result: bool,
) -> bool {
    result == detached_home_observation_equal(expected, observed)
}

pub open spec fn detached_checkpoint_member(
    target: (&str, &str), members: Seq<cma_sandbox_contract::native_pool::NativePoolMember>,
) -> bool {
    exists|i: int| #[trigger] provision_checkpoint_member_match(target, members, i)
}

pub open spec fn detached_checkpoint_readback_result(
    revision: u64, expected: &DetachedHomeObservation<'_>, proved: &RetainedCleanupObservation<'_>,
    observed: Option<&DetachedCheckpointObservation<'_>>, result: bool,
) -> bool {
    result == (
        observed is Some
        && observed->0.revision == revision
        && detached_home_observation_equal(expected, &observed->0.authority)
        && observed->0.checkpoint is Some
        && retained_cleanup_observation_equal(proved, &observed->0.checkpoint->0)
        && detached_checkpoint_member((expected.sandbox_name, expected.sandbox_uid), proved.members@)
    )
}

pub open spec fn detached_checkpoint_capture_result(
    revision: u64, observed_revision: u64, sandbox: &str, receipt: &PreparedVolumeReceipt<'_>,
    checkpoint: RetainedCleanup<'_>, result: bool,
) -> bool {
    result == (
        revision == observed_revision
        && receipt.native_authority is Some
        && checkpoint.recorded is Some
        && same_native_claim_sequences(receipt.native_authority->0.claim@, checkpoint.recorded->0@)
        && detached_checkpoint_member((sandbox, receipt.native_authority->0.sandbox_uid), checkpoint.members@)
    )
}

pub open spec fn cold_checkpoint_readback_result(
    proved: Option<&RetainedCleanupObservation<'_>>,
    stored: Option<&RetainedCleanupObservation<'_>>, result: bool,
) -> bool {
    result == (
        (proved is Some) == (stored is Some)
        && (proved is Some && stored is Some ==> retained_cleanup_observation_equal(proved->0, stored->0))
    )
}

}
