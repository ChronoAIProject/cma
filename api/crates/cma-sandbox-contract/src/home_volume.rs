//! Durable Home allocation and the exact receipt returned by its authority.

use cma_runtime_wire::{
    home_volume::HomeVolumeRequest,
    runtime_failure::WireValueError,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::home_routing::{
    check_home_attachment_sandbox, home_receipt_authority, home_receipt_matches_allocation,
    native_home_receipt_matches,
};

/// Read the original coordinates from the concrete provider authority.
pub trait NativeHomeReceiptAuthority {
    type Error: From<WireValueError>;

    fn request(&self) -> &HomeVolumeRequest;
    fn pvc_uid(&self) -> &str;
    fn storage_reference(&self) -> Result<String, Self::Error>;
}

/// Opaque physical identity. Reusing a reference cannot replace its generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "A: Deserialize<'de>"))]
pub struct HomeVolumeReceipt<A> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_authority: Option<Box<A>>,
    pub volume_id: String,
    pub request_sha256: String,
    pub storage_reference: String,
    pub storage_generation: String,
}

impl<A: NativeHomeReceiptAuthority> HomeVolumeReceipt<A> {
    // formal: core — Require a valid request and its exact receipt before validating controller ownership. | Stored request digest and provider authority | Use the original volume, digest and identifiers before checking the original controller mode, request, PVC UID and reference. | home_routing::home_receipt_matches_allocation
    pub fn validate_for(&self, request: &HomeVolumeRequest) -> Result<(), A::Error> {
        request.validate()?;
        if !home_receipt_matches_allocation(
            &self.volume_id,
            &request.volume_id,
            || self.request_sha256 == request.computed_sha256(),
            &self.storage_reference,
            &self.storage_generation,
        ) {
            return Err(invalid("home storage receipt does not match its allocation").into());
        }
        if let Some(origin) = home_receipt_authority(
            request.policy.is_native_vct(),
            self.native_authority.as_deref(),
        )
        .map_err(invalid)?
        {
            if !native_home_receipt_matches(
                origin.pvc_uid(),
                &self.storage_generation,
                || origin.request() == request,
                || {
                    origin
                        .storage_reference()
                        .map(|reference| reference == self.storage_reference)
                },
            )? {
                return Err(invalid("native home authority does not match its allocation").into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeVolumeAttachment<A> {
    pub request: HomeVolumeRequest,
    pub receipt: HomeVolumeReceipt<A>,
}

impl<A: NativeHomeReceiptAuthority> HomeVolumeAttachment<A> {
    // formal: core — Validate the exact Home receipt before encoding the complete attachment identity. | Serde, SHA-256 and Base64 encoding | Apply the original receipt check first and encode the complete unchanged attachment using the existing digest and alphabet. | home_routing::home_receipt_matches_allocation
    pub fn identity(&self) -> Result<String, A::Error>
    where
        A: Serialize,
    {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        self.receipt.validate_for(&self.request)?;
        let encoded = serde_json::to_vec(self)
            .map_err(|_| invalid("durable home identity cannot be encoded"))?;
        Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(encoded)))
    }

    // formal: core — Validate the exact receipt before comparing the request Sandbox with the requested Sandbox. | Home receipt validation | Preserve the first receipt error and pass the original Sandbox IDs into the checked comparison. | home_routing::check_home_attachment_sandbox
    pub fn validate_for(&self, sandbox_id: &str) -> Result<(), A::Error> {
        self.receipt.validate_for(&self.request)?;
        check_home_attachment_sandbox(&self.request.sandbox_id, sandbox_id)
            .map_err(|detail| invalid(detail).into())
    }
}

// formal: no decision — Wrap the original rejection detail.
fn invalid(detail: &str) -> WireValueError {
    WireValueError::Rejected(detail.into())
}
