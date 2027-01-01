use cma_runtime_wire::home_snapshot_export::{HomeSnapshotExportReceipt, HomeSnapshotExportRequest};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RetainedRequest {
    image_generation: u64,
}

#[test]
fn retained_snapshot_export_keeps_provider_time_and_checkpoint_order() {
    const REQUEST: &str = r#"{"snapshot":{"capture_id":"capture-one","epoch":2,"home":{"request":{"volume_id":"home","sandbox_id":"sb","policy":{"storage_class":"standard","capacity_gib":4}},"receipt":{"volume_id":"home","request_sha256":"digest","storage_reference":"home-volume","storage_generation":"generation"}},"snapshot_class":"standard"},"observation":{"receipt":{"capture_id":"capture-one","request_sha256":"digest","snapshot_reference":"snap","snapshot_generation":"002"},"captured_at":"2026-09-10T00:00:01.987654321Z","ready":true},"runtime_generation":1,"conversations":[{"agent_id":"a","conversation_id":"conversation"}]}"#;
    let request: HomeSnapshotExportRequest<RetainedRequest> = serde_json::from_str(REQUEST).unwrap();
    assert_eq!(request.snapshot.epoch, 2);
    assert_eq!(request.observation.captured_at.as_deref(), Some("2026-09-10T00:00:01.987654321Z"));
    assert_eq!(serde_json::to_string(&request).unwrap(), REQUEST);

    const RECEIPT: &str = r#"{"request_sha256":"digest","checkpoint":{"epoch":2,"object_reference":"home-a.cma","sha256":"a","writers":"resumed"},"archive_bytes":32,"conversations":[{"identity":{"agent_id":"a","conversation_id":"conversation"},"archive_sha256":"b"}]}"#;
    let receipt: HomeSnapshotExportReceipt = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt.checkpoint.epoch, request.snapshot.epoch);
    assert_eq!(receipt.conversations[0].identity, request.conversations[0]);
    assert_eq!(serde_json::to_string(&receipt).unwrap(), RECEIPT);
    let mut forged = serde_json::to_value(&receipt).unwrap();
    forged["checkpoint"]["unknown"] = false.into();
    assert!(serde_json::from_value::<HomeSnapshotExportReceipt>(forged).is_err());
}
