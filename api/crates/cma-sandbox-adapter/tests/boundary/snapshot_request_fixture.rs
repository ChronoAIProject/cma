pub(super) fn snapshot_request_fixture() -> cma_sandbox_adapter::HomeSnapshotRequest {
    use cma_sandbox_adapter::{
        HomeSnapshotRequest, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt,
        HomeVolumeRequest,
    };
    HomeSnapshotRequest {
        capture_id: "capture-é".into(),
        epoch: 0x0102_0304_0506_0708,
        home: HomeVolumeAttachment {
            request: HomeVolumeRequest {
                volume_id: "home-one".into(),
                sandbox_id: "sbx_one".into(),
                policy: HomeVolumePolicy {
                    mode: Default::default(),
                    storage_class: "test-home".into(),
                    capacity_gib: 4,
                    template_name: "seed".into(),
                    template_generation: "seed-uid".into(),
                },
                scope: None,
            },
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: "home-one".into(),
                request_sha256: "2b309f645f5ad226edb8b520f6152d94a8e60b63156d2fac8a6e79dc7a588be6"
                    .into(),
                storage_reference: "disk-one".into(),
                storage_generation: "disk-uid".into(),
            },
        },
        snapshot_class: "snapshot-class".into(),
    }
}
