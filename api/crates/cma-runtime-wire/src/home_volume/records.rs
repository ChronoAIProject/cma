//! Durable allocation and provider authority without a Kubernetes dependency.
use super::HomeVolumeRequest;
use crate::agent_sandbox::pool::home_origin::NativePoolHomeOrigin;
use serde::{Deserialize, Serialize};

/// A legacy receipt omits native authority. Native custody retains the full original request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
