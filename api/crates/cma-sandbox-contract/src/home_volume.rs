//! Check the exact retained Wire Home allocation and its provider receipt.

use cma_runtime_wire::runtime_failure::WireValueError;
use serde::Serialize;
use sha2::{Digest, Sha256};

pub use cma_runtime_wire::home_volume::{
    HomeVolumeAttachment, HomeVolumeAuthority, HomeVolumeReceipt, HomeVolumeRequest,
};

use cma_runtime_wire::agent_sandbox::pool::home_origin::NativePoolHomeOrigin;

use crate::home_receipt::{
    home_receipt_decision_with, ExpectedHomeDigest, HomeReceiptCheckError, HomeReceiptIdentity,
    HomeReceiptRefusal, NativeHomeIdentity,
};
use crate::home_routing::check_home_attachment_sandbox;

// formal: core — Supply the generic provider's original reference result to the checked receipt decision. | home_receipt::home_receipt_decision_with
pub fn validate_receipt<Request>(
    receipt: &HomeVolumeReceipt<Request>,
    request: &HomeVolumeRequest,
) -> Result<(), Request::Error>
where
    Request: HomeVolumeAuthority,
    Request::Error: From<WireValueError>,
{
    validate_receipt_with(
        receipt,
        request,
        Some(NativePoolHomeOrigin::storage_reference),
    )
}

// formal: core — Supply the original native assignment and reference bytes to the checked receipt decision. | home_receipt::home_receipt_decision_with
pub fn validate_native_receipt<Request>(
    receipt: &HomeVolumeReceipt<Request>,
    request: &HomeVolumeRequest,
) -> Result<(), Request::Error>
where
    Request: HomeVolumeAuthority,
    Request::Error: From<WireValueError>,
{
    validate_receipt_with(receipt, request, None)
}

// formal: blocked — The original Wire request validation, SHA-256 and deferred storage provider supply observations to home_receipt_decision_with. | home_volume::native_home_attachment_keeps_the_original_receipt_and_provider_error
fn validate_receipt_with<Request>(
    receipt: &HomeVolumeReceipt<Request>,
    request: &HomeVolumeRequest,
    provider_reference: Option<
        fn(&NativePoolHomeOrigin<Request>) -> Result<String, Request::Error>,
    >,
) -> Result<(), Request::Error>
where
    Request: HomeVolumeAuthority,
    Request::Error: From<WireValueError>,
{
    request.validate()?;
    let origin = receipt.native_authority.as_deref();
    let reference = provider_reference
        .zip(origin)
        .map(|(read, origin)| move || read(origin));
    home_receipt_decision_with(
        HomeReceiptIdentity {
            volume_id: &receipt.volume_id,
            request_sha256: &receipt.request_sha256,
            storage_reference: &receipt.storage_reference,
            storage_generation: &receipt.storage_generation,
        },
        request,
        &request.volume_id,
        request.policy.is_native_vct(),
        origin.map(|origin| NativeHomeIdentity {
            home: origin.claim.request.home_request(),
            pvc_uid: &origin.pvc_uid,
            sandbox_name: origin.claim.sandbox_name.as_deref(),
        }),
        ExpectedHomeDigest::Deferred(|| request.computed_sha256()),
        |claimed: &HomeVolumeRequest, requested| claimed == requested,
        reference,
    )
    .map_err(|error| match error {
        HomeReceiptCheckError::Provider(error) => error,
        HomeReceiptCheckError::Refused(refusal) => invalid(match refusal {
            HomeReceiptRefusal::Allocation => "home storage receipt does not match its allocation",
            HomeReceiptRefusal::MissingAuthority => "native home authority is missing",
            HomeReceiptRefusal::Authority => "native home authority does not match its allocation",
            HomeReceiptRefusal::Unassigned => "native home has no assigned Sandbox",
            HomeReceiptRefusal::LegacyAuthority => {
                "legacy home cannot change controller ownership mode"
            }
        })
        .into(),
    })
}

// formal: core — Validate the exact retained receipt before encoding all original attachment fields. | Serde and the existing Home digest | Validate the complete unchanged receipt before serializing all original fields. | home_receipt::home_receipt_decision_with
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
