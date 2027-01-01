use cma_runtime_wire::{
    agent_sandbox::pool::{claim::NativePoolClaim, home_origin::NativePoolHomeOrigin},
    home_volume::{HomeVolumeAttachment, HomeVolumeAuthority, HomeVolumeReceipt, HomeVolumeRequest},
    runtime_failure::WireValueError,
};
use cma_sandbox_contract::home_volume;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixtureRequest {
    pub request: HomeVolumeRequest,
    pub storage_reference: Option<String>,
}

pub fn origin(
    request: &HomeVolumeRequest,
    pvc_uid: String,
    storage_reference: Option<String>,
) -> NativePoolHomeOrigin<FixtureRequest> {
    NativePoolHomeOrigin::new(
        NativePoolClaim {
            request: FixtureRequest { request: request.clone(), storage_reference },
            name: "claim".into(),
            uid: "claim-uid".into(),
            resource_version: "1".into(),
            sandbox_name: Some("sandbox".into()),
        },
        "sandbox-uid".into(),
        pvc_uid,
    )
}

impl HomeVolumeAuthority for FixtureRequest {
    type Error = WireValueError;

    fn home_request(&self) -> &HomeVolumeRequest {
        &self.request
    }

    fn validate_receipt(
        receipt: &HomeVolumeReceipt<Self>,
        request: &HomeVolumeRequest,
    ) -> Result<(), Self::Error> {
        home_volume::validate_receipt(receipt, request)
    }

    fn attachment_identity(attachment: &HomeVolumeAttachment<Self>) -> Result<String, Self::Error> {
        home_volume::attachment_identity(attachment)
    }

    fn validate_attachment(
        attachment: &HomeVolumeAttachment<Self>,
        sandbox_id: &str,
    ) -> Result<(), Self::Error> {
        home_volume::validate_attachment(attachment, sandbox_id)
    }

    fn validate_origin(
        _: &NativePoolHomeOrigin<Self>,
        _: &str,
        _: &str,
        _: &HomeVolumeRequest,
    ) -> Result<(), Self::Error> {
        unreachable!("this fixture only validates the retained Home receipt")
    }

    fn storage_reference(origin: &NativePoolHomeOrigin<Self>) -> Result<String, Self::Error> {
        origin.claim.request.storage_reference.clone()
            .ok_or_else(|| WireValueError::Unavailable("original provider error".into()))
    }
}
