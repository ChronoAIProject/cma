//! Durable allocation and provider authority without a Kubernetes dependency.
use super::HomeVolumeRequest;
use crate::agent_sandbox::pool::home_origin::NativePoolHomeOrigin;
use serde::{Deserialize, Serialize};

/// A legacy receipt omits native authority. Native custody retains the full original request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct HomeVolumeReceipt<Request> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_authority: Option<Box<NativePoolHomeOrigin<Request>>>,
    pub volume_id: String,
    pub request_sha256: String,
    pub storage_reference: String,
    pub storage_generation: String,
}

/// The durable allocation and receipt in their original identity-hash order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeVolumeAttachment<Request> {
    pub request: HomeVolumeRequest,
    pub receipt: HomeVolumeReceipt<Request>,
}

/// Provider policy for a concrete retained Home request. The stored records
/// keep their original fields while the provider owns validation and identity.
pub trait HomeVolumeAuthority: Sized {
    type Error;

    /// Borrow the Home allocation in the original provider request.
    fn home_request(&self) -> &HomeVolumeRequest;

    fn validate_receipt(
        receipt: &HomeVolumeReceipt<Self>,
        request: &HomeVolumeRequest,
    ) -> Result<(), Self::Error>;
    fn attachment_identity(attachment: &HomeVolumeAttachment<Self>) -> Result<String, Self::Error>;
    fn validate_attachment(
        attachment: &HomeVolumeAttachment<Self>,
        sandbox_id: &str,
    ) -> Result<(), Self::Error>;
    fn validate_origin(
        origin: &NativePoolHomeOrigin<Self>,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<(), Self::Error>;
    fn storage_reference(origin: &NativePoolHomeOrigin<Self>) -> Result<String, Self::Error>;
}

impl<Request: HomeVolumeAuthority> HomeVolumeReceipt<Request> {
    // formal: no decision — Delegate the original receipt and request to the provider policy.
    pub fn validate_for(&self, request: &HomeVolumeRequest) -> Result<(), Request::Error> {
        Request::validate_receipt(self, request)
    }
}

impl<Request: HomeVolumeAuthority> HomeVolumeAttachment<Request> {
    // formal: no decision — Forward the whole retained attachment to the provider identity policy.
    pub fn identity(&self) -> Result<String, Request::Error> {
        Request::attachment_identity(self)
    }

    // formal: no decision — Forward the retained attachment and Sandbox argument unchanged.
    pub fn validate_for(&self, sandbox_id: &str) -> Result<(), Request::Error> {
        Request::validate_attachment(self, sandbox_id)
    }
}
