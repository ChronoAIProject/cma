//! Exact detached Home and native cleanup evidence used by cold Create rollback.

use cma_operation_runner::fenced_timeout::provision_sandbox_rules::provision_checkpoint_member;
use layer3_adapter::agent_sandbox::{
    NativePoolCleanup, RetainedCleanup, RetainedCleanupObservation,
    retained_native_cleanup_observation, retained_native_cleanup_views_match, same_claim_fields,
};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumeRequest, PreparedVolumeReceipt,
    observe_prepared_volume_receipt, same_prepared_volume_receipt, same_volume_request,
};

use super::DetachedHomeAuthority;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("detached_checkpoint_spec.rs");

/// The exact fields of one retained detached Home, including both persisted receipts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DetachedHomeObservation<'a> {
    pub claim_name: &'a str,
    pub claim_uid: &'a str,
    pub sandbox_name: &'a str,
    pub sandbox_uid: &'a str,
    pub pvc_name: &'a str,
    pub pvc_uid: &'a str,
    pub pool_id: &'a str,
    pub image: &'a str,
    pub attachment_request: &'a HomeVolumeRequest,
    pub attachment_receipt: PreparedVolumeReceipt<'a>,
    pub receipt: PreparedVolumeReceipt<'a>,
}

// formal: blocked — Observe the original detached record and both original receipts. | provider collection traversal | The checked detached decision uses all fields and the two independent receipt observations. | detached_checkpoint::detached_readback_preserves_the_complete_record
fn observe_detached_home(detached: &DetachedHomeAuthority) -> DetachedHomeObservation<'_> {
    let DetachedHomeAuthority {
        claim_name,
        claim_uid,
        sandbox_name,
        sandbox_uid,
        pvc_name,
        pvc_uid,
        pool_id,
        image,
        home_attachment: HomeVolumeAttachment { request, receipt },
        home_receipt,
    } = detached;
    DetachedHomeObservation {
        claim_name,
        claim_uid,
        sandbox_name,
        sandbox_uid,
        pvc_name,
        pvc_uid,
        pool_id,
        image,
        attachment_request: request,
        attachment_receipt: observe_prepared_volume_receipt(receipt),
        receipt: observe_prepared_volume_receipt(home_receipt),
    }
}

// formal: blocked — Observe both original detached Homes and compare their complete views. | provider collection traversal | detached_home_views_match compares the two observations without a checkpoint or revision. | detached_checkpoint::detached_readback_preserves_the_complete_record
pub fn detached_home_matches(
    expected: &DetachedHomeAuthority,
    observed: &DetachedHomeAuthority,
) -> bool {
    detached_home_views_match(
        &observe_detached_home(expected),
        &observe_detached_home(observed),
    )
}

/// Rule — Compare all detached identity fields, the attachment request and its two stored receipts.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures detached_home_views_result(expected, observed, result),
))]
pub fn detached_home_views_match(
    expected: &DetachedHomeObservation<'_>,
    observed: &DetachedHomeObservation<'_>,
) -> bool {
    expected.claim_name == observed.claim_name
        && expected.claim_uid == observed.claim_uid
        && expected.sandbox_name == observed.sandbox_name
        && expected.sandbox_uid == observed.sandbox_uid
        && expected.pvc_name == observed.pvc_name
        && expected.pvc_uid == observed.pvc_uid
        && expected.pool_id == observed.pool_id
        && expected.image == observed.image
        && same_volume_request(expected.attachment_request, observed.attachment_request)
        && same_prepared_volume_receipt(&expected.attachment_receipt, &observed.attachment_receipt)
        && same_prepared_volume_receipt(&expected.receipt, &observed.receipt)
}

/// One retained detached record and its optional checkpoint from the fenced read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DetachedCheckpointObservation<'a> {
    pub revision: u64,
    pub authority: DetachedHomeObservation<'a>,
    pub checkpoint: Option<RetainedCleanupObservation<'a>>,
}

// formal: blocked — Read both exact detached values and the provider and Store checkpoints. | provider collection traversal | detached_checkpoint_readback decides on the complete observations, with absent Store data kept absent. | detached_checkpoint::detached_readback_preserves_the_complete_record
pub fn detached_checkpoint_matches(
    revision: u64,
    detached: &DetachedHomeAuthority,
    proved: &NativePoolCleanup,
    observed: Option<(u64, &DetachedHomeAuthority, Option<&NativePoolCleanup>)>,
) -> bool {
    let expected = observe_detached_home(detached);
    let proved = retained_native_cleanup_observation(proved);
    let observed =
        observed.map(
            |(revision, authority, checkpoint)| DetachedCheckpointObservation {
                revision,
                authority: observe_detached_home(authority),
                checkpoint: checkpoint.map(retained_native_cleanup_observation),
            },
        );
    detached_checkpoint_readback(revision, &expected, &proved, observed.as_ref())
}

/// Rule — Require the original revision, entire detached record, exact checkpoint and original member.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures detached_checkpoint_readback_result(revision, expected, proved, observed, result),
))]
pub fn detached_checkpoint_readback(
    revision: u64,
    expected: &DetachedHomeObservation<'_>,
    proved: &RetainedCleanupObservation<'_>,
    observed: Option<&DetachedCheckpointObservation<'_>>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    observed.revision == revision
        && detached_home_views_match(expected, &observed.authority)
        && match &observed.checkpoint {
            Some(stored) => retained_native_cleanup_views_match(proved.as_view(), stored.as_view()),
            None => false,
        }
        && provision_checkpoint_member(
            (expected.sandbox_name, expected.sandbox_uid),
            proved.members,
        )
}

// formal: blocked — Observe the exact detached receipt and original checkpoint before capture. | provider collection traversal | detached_checkpoint_capture decides revision, full Claim and member using their own records. | detached_checkpoint::detached_capture_requires_the_receipt_claim_and_bound_member
pub fn detached_capture_matches(
    revision: u64,
    observed_revision: u64,
    detached: &DetachedHomeAuthority,
    checkpoint: &NativePoolCleanup,
) -> bool {
    let receipt = observe_prepared_volume_receipt(&detached.home_receipt);
    let checkpoint = retained_native_cleanup_observation(checkpoint);
    detached_checkpoint_capture(
        revision,
        observed_revision,
        detached.sandbox_name.as_str(),
        &receipt,
        checkpoint.as_view(),
    )
}

/// Rule — Capture the same revision and original full receipt Claim with its bound member.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures detached_checkpoint_capture_result(revision, observed_revision, sandbox, receipt, checkpoint, result),
))]
pub fn detached_checkpoint_capture(
    revision: u64,
    observed_revision: u64,
    sandbox: &str,
    receipt: &PreparedVolumeReceipt<'_>,
    checkpoint: RetainedCleanup<'_>,
) -> bool {
    if revision != observed_revision {
        return false;
    }
    match (&receipt.native_authority, checkpoint.recorded) {
        (Some(origin), Some(recorded)) => {
            same_claim_fields(origin.claim.as_slice(), recorded)
                && provision_checkpoint_member((sandbox, origin.sandbox_uid), checkpoint.members)
        }
        _ => false,
    }
}

// formal: blocked — Observe the exact optional checkpoints returned by provider and Store. | provider collection traversal | cold_checkpoint_readback checks presence and both complete checkpoint values. | detached_checkpoint::cold_provider_checkpoint_preserves_optional_ordered_evidence
pub fn cold_checkpoint_matches(
    proved: Option<&NativePoolCleanup>,
    stored: Option<&NativePoolCleanup>,
) -> bool {
    let proved = proved.map(retained_native_cleanup_observation);
    let stored = stored.map(retained_native_cleanup_observation);
    cold_checkpoint_readback(proved.as_ref(), stored.as_ref())
}

/// Rule — Preserve both absent checkpoints or match the full provider and Store checkpoints.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures cold_checkpoint_readback_result(proved, stored, result),
))]
pub fn cold_checkpoint_readback(
    proved: Option<&RetainedCleanupObservation<'_>>,
    stored: Option<&RetainedCleanupObservation<'_>>,
) -> bool {
    match (proved, stored) {
        (None, None) => true,
        (Some(proved), Some(stored)) => {
            retained_native_cleanup_views_match(proved.as_view(), stored.as_view())
        }
        _ => false,
    }
}
