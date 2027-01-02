use crate::agent_sandbox::{ClaimField, same_claim_fields};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_equality_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedVolumeAuthority<'a> {
    pub sandbox_uid: &'a str,
    pub pvc_uid: &'a str,
    pub claim: Vec<ClaimField<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedVolumeReceipt<'a> {
    pub volume_id: &'a str,
    pub request_sha256: &'a str,
    pub storage_reference: &'a str,
    pub storage_generation: &'a str,
    pub native_authority: Option<PreparedVolumeAuthority<'a>>,
}

// Rule — Compare the exact receipt and optional native Sandbox, PVC and Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_volume_receipt_result(left, right, result)))]
pub fn same_prepared_volume_receipt(
    left: &PreparedVolumeReceipt<'_>,
    right: &PreparedVolumeReceipt<'_>,
) -> bool {
    left.volume_id == right.volume_id
        && left.request_sha256 == right.request_sha256
        && left.storage_reference == right.storage_reference
        && left.storage_generation == right.storage_generation
        && match (&left.native_authority, &right.native_authority) {
            (Some(left), Some(right)) => {
                left.sandbox_uid == right.sandbox_uid
                    && left.pvc_uid == right.pvc_uid
                    && same_claim_fields(left.claim.as_slice(), right.claim.as_slice())
            }
            (None, None) => true,
            _ => false,
        }
}
