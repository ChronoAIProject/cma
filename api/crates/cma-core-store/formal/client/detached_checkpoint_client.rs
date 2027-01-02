use cma_core_store::create_rollback::detached_checkpoint::{
    cold_checkpoint_readback, detached_checkpoint_capture, detached_checkpoint_readback,
    detached_home_views_match,
    DetachedCheckpointObservation, DetachedHomeObservation,
};
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::provision_checkpoint_member_match;
use layer3_adapter::agent_sandbox::{
    retained_cleanup_observation_equal, same_native_claim_sequences, RetainedCleanup,
    RetainedCleanupObservation,
};
use layer3_adapter::{prepared_volume_receipt_equal, volume_request_equal, PreparedVolumeReceipt};
use vstd::prelude::*;

verus! {

pub fn check_detached_home_views(
    expected: &DetachedHomeObservation<'_>, observed: &DetachedHomeObservation<'_>,
) {
    let actual = detached_home_views_match(expected, observed);
    let ghost agrees = {
        &&& expected.claim_name@ == observed.claim_name@
        &&& expected.claim_uid@ == observed.claim_uid@
        &&& expected.sandbox_name@ == observed.sandbox_name@
        &&& expected.sandbox_uid@ == observed.sandbox_uid@
        &&& expected.pvc_name@ == observed.pvc_name@
        &&& expected.pvc_uid@ == observed.pvc_uid@
        &&& expected.pool_id@ == observed.pool_id@
        &&& expected.image@ == observed.image@
        &&& volume_request_equal(expected.attachment_request, observed.attachment_request)
        &&& prepared_volume_receipt_equal(&expected.attachment_receipt, &observed.attachment_receipt)
        &&& prepared_volume_receipt_equal(&expected.receipt, &observed.receipt)
    };
    assert(actual == agrees); // checks detached_home_views_result with detached_checkpoint_client::check_detached_home_views in detached_checkpoint::detached_readback_preserves_the_complete_record
}

pub fn check_detached_checkpoint_readback(
    revision: u64, expected: &DetachedHomeObservation<'_>, proved: &RetainedCleanupObservation<'_>,
    observed: Option<&DetachedCheckpointObservation<'_>>,
) {
    let actual = detached_checkpoint_readback(revision, expected, proved, observed);
    let missing = detached_checkpoint_readback(revision, expected, proved, None);
    let ghost agrees = match observed {
        Some(observed) => {
            let held = &observed.authority;
            &&& revision == observed.revision
            &&& expected.claim_name@ == held.claim_name@
            &&& expected.claim_uid@ == held.claim_uid@
            &&& expected.sandbox_name@ == held.sandbox_name@
            &&& expected.sandbox_uid@ == held.sandbox_uid@
            &&& expected.pvc_name@ == held.pvc_name@
            &&& expected.pvc_uid@ == held.pvc_uid@
            &&& expected.pool_id@ == held.pool_id@
            &&& expected.image@ == held.image@
            &&& volume_request_equal(expected.attachment_request, held.attachment_request)
            &&& prepared_volume_receipt_equal(&expected.attachment_receipt, &held.attachment_receipt)
            &&& prepared_volume_receipt_equal(&expected.receipt, &held.receipt)
            &&& observed.checkpoint is Some
            &&& retained_cleanup_observation_equal(proved, &observed.checkpoint->0)
            &&& exists|i: int| #[trigger] provision_checkpoint_member_match(
                (expected.sandbox_name, expected.sandbox_uid), proved.members@, i,
            )
        }
        None => false,
    };
    assert(actual == agrees && !missing); // checks detached_checkpoint_readback_result with detached_checkpoint_client::check_detached_checkpoint_readback in detached_checkpoint::detached_readback_preserves_the_complete_record
}

pub fn check_detached_checkpoint_capture(
    revision: u64, observed: u64, member_name: &str, receipt: &PreparedVolumeReceipt<'_>,
    checkpoint: RetainedCleanup<'_>,
) {
    let actual = detached_checkpoint_capture(revision, observed, member_name, receipt, checkpoint);
    let stale = detached_checkpoint_capture(4, 5, member_name, receipt, checkpoint);
    let ghost matches = receipt.native_authority is Some
        && checkpoint.recorded is Some
        && same_native_claim_sequences(receipt.native_authority->0.claim@, checkpoint.recorded->0@)
        && exists|i: int| #[trigger] provision_checkpoint_member_match(
            (member_name, receipt.native_authority->0.sandbox_uid), checkpoint.members@, i,
        );
    assert((actual <==> (revision == observed && matches)) && !stale); // checks detached_checkpoint_capture_result with detached_checkpoint_client::check_detached_checkpoint_capture in detached_checkpoint::detached_capture_requires_the_receipt_claim_and_bound_member
}

pub fn check_cold_checkpoint_readback(
    proved: Option<&RetainedCleanupObservation<'_>>, stored: Option<&RetainedCleanupObservation<'_>>,
    present: &RetainedCleanupObservation<'_>,
) {
    let actual = cold_checkpoint_readback(proved, stored);
    let absent = cold_checkpoint_readback(None, None);
    let missing = cold_checkpoint_readback(Some(present), None);
    let unexpected = cold_checkpoint_readback(None, Some(present));
    let ghost agrees = match (proved, stored) {
        (None, None) => true,
        (Some(proved), Some(stored)) => retained_cleanup_observation_equal(proved, stored),
        _ => false,
    };
    assert(actual == agrees && absent && !missing && !unexpected); // checks cold_checkpoint_readback_result with detached_checkpoint_client::check_cold_checkpoint_readback in detached_checkpoint::cold_provider_checkpoint_preserves_optional_ordered_evidence
}

}
