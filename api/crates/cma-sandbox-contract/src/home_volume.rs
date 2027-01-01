//! Check the exact retained Wire Home allocation and its provider receipt.

use cma_runtime_wire::runtime_failure::WireValueError;
use serde::Serialize;
use sha2::{Digest, Sha256};

pub use cma_runtime_wire::home_volume::{
    HomeVolumeAttachment, HomeVolumeAuthority, HomeVolumeReceipt, HomeVolumeRequest,
};

use crate::home_routing::{
    check_home_attachment_sandbox, home_receipt_authority, home_receipt_matches_allocation,
    native_home_receipt_matches,
};

// formal: core — Validate the original request and receipt before checking the retained native allocation. | Exact Wire Home digest and provider authority | Supply the raw allocation, retained origin and deferred provider reference in the original order. | home_routing::home_receipt_matches_allocation
pub fn validate_receipt<Request>(
    receipt: &HomeVolumeReceipt<Request>,
    request: &HomeVolumeRequest,
) -> Result<(), Request::Error>
where
    Request: HomeVolumeAuthority,
    Request::Error: From<WireValueError>,
{
    request.validate()?;
    if !home_receipt_matches_allocation(
        &receipt.volume_id,
        &request.volume_id,
        || receipt.request_sha256 == request.computed_sha256(),
        &receipt.storage_reference,
        &receipt.storage_generation,
    ) {
        return Err(invalid("home storage receipt does not match its allocation").into());
    }
    if let Some(origin) = home_receipt_authority(
        request.policy.is_native_vct(),
        receipt.native_authority.as_deref(),
    )
    .map_err(invalid)?
    {
        if !native_home_receipt_matches(
            &origin.pvc_uid,
            &receipt.storage_generation,
            || origin.claim.request.home_request() == request,
            || origin.storage_reference().map(|observed| observed == receipt.storage_reference),
        )? {
            return Err(invalid("native home authority does not match its allocation").into());
        }
    }
    Ok(())
}

// formal: core — Validate the exact retained receipt before encoding all original attachment fields. | Serde and the existing Home digest | Validate the complete unchanged receipt before serializing all original fields. | home_routing::home_receipt_matches_allocation
pub fn attachment_identity<Request>(
    attachment: &HomeVolumeAttachment<Request>,
) -> Result<String, Request::Error>
where
    Request: HomeVolumeAuthority + Serialize,
    Request::Error: From<WireValueError>,
{
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    attachment.receipt.validate_for(&attachment.request)?;
    let encoded = serde_json::to_vec(attachment)
        .map_err(|_| invalid("durable home identity cannot be encoded"))?;
    Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(encoded)))
}

// formal: core — Validate the retained receipt before comparing its original Sandbox. | home_routing::check_home_attachment_sandbox
pub fn validate_attachment<Request>(
    attachment: &HomeVolumeAttachment<Request>,
    sandbox_id: &str,
) -> Result<(), Request::Error>
where
    Request: HomeVolumeAuthority,
    Request::Error: From<WireValueError>,
{
    attachment.receipt.validate_for(&attachment.request)?;
    check_home_attachment_sandbox(&attachment.request.sandbox_id, sandbox_id)
        .map_err(|detail| invalid(detail).into())
}

// formal: no decision — Wrap the original rejection detail.
fn invalid(detail: &str) -> WireValueError {
    WireValueError::Rejected(detail.into())
}
