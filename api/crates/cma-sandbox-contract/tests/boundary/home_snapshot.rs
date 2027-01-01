use cma_runtime_wire::{
    home_volume::{HomeVolumePolicy, HomeVolumeRequest},
    runtime_failure::WireValueError,
};
use cma_runtime_wire::home_snapshot::HomeSnapshotPolicy;
use cma_sandbox_contract::{
    home_snapshot::{self, HomeSnapshotReceipt, HomeSnapshotRequest},
    home_volume::{HomeVolumeAttachment, HomeVolumeReceipt},
};

use crate::home_volume_policy::FixtureRequest;

impl HomeSnapshotPolicy for FixtureRequest {
    fn validate_snapshot(request: &HomeSnapshotRequest<Self>) -> Result<(), Self::Error> {
        home_snapshot::validate_snapshot(request)
    }

    fn snapshot_digest(request: &HomeSnapshotRequest<Self>) -> String {
        home_snapshot::snapshot_digest(request)
    }

    fn validate_snapshot_receipt(
        receipt: &HomeSnapshotReceipt,
        request: &HomeSnapshotRequest<Self>,
    ) -> Result<(), Self::Error> {
        home_snapshot::validate_snapshot_receipt(receipt, request)
    }
}

#[test]
fn snapshot_capture_and_receipt_keep_epoch_and_original_identity() {
    let home = HomeVolumeRequest {
        volume_id: "volume".into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 1,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        },
        scope: None,
    };
    let mut request = HomeSnapshotRequest::<FixtureRequest> {
        capture_id: "capture".into(),
        epoch: 1,
        home: HomeVolumeAttachment {
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: home.volume_id.clone(),
                request_sha256: home.computed_sha256(),
                storage_reference: "home-example".into(),
                storage_generation: "pvc-example".into(),
            },
            request: home,
        },
        snapshot_class: "class".into(),
    };
    let original = HomeSnapshotReceipt {
        capture_id: request.capture_id.clone(),
        request_sha256: request.computed_sha256(),
        snapshot_reference: "snapshot".into(),
        snapshot_generation: "uid".into(),
    };
    assert_eq!(original.validate_for(&request), Ok(()));
    let refused =
        WireValueError::Rejected("home snapshot authority does not match its capture".into());
    request.epoch = 0;
    assert_eq!(request.validate(), Err(refused.clone()));
    request.epoch = 1;

    let mut different = original.clone();
    different.capture_id = "another-capture".into();
    assert_eq!(different.validate_for(&request), Err(refused.clone()));
    different = original;
    different.snapshot_generation = "é".repeat(126) + "a";
    assert_eq!(different.validate_for(&request), Ok(()));
    different.snapshot_generation.push('b');
    assert_eq!(different.validate_for(&request), Err(refused));

    request.home.receipt.request_sha256.clear();
    request.epoch = 0;
    assert_eq!(
        different.validate_for(&request),
        Err(WireValueError::Rejected(
            "home storage receipt does not match its allocation".into()
        )),
    );
}
