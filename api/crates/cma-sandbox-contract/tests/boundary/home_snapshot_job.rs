use cma_sandbox_contract::{
    home_snapshot_job::{HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobRequest},
    home_snapshot_view::HomeSnapshotViewObservation,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecordedRequest {
    generation: u64,
}

#[test]
fn snapshot_job_preserves_native_record_and_exact_attempt() {
    const REQUEST: &str = r#"{"export":{"snapshot":{"capture_id":"c","epoch":2,"home":{"request":{"volume_id":"home","sandbox_id":"sb","policy":{"storage_class":"standard","capacity_gib":4}},"receipt":{"volume_id":"home","request_sha256":"sha","storage_reference":"source","storage_generation":"g"}},"snapshot_class":"standard"},"observation":{"receipt":{"capture_id":"c","request_sha256":"sha","snapshot_reference":"snap","snapshot_generation":"002"},"captured_at":"2026-09-10T00:00:01.987654321Z","ready":true},"runtime_generation":1,"conversations":[]},"view":{"request_sha256":"sha","volume_reference":"view","volume_generation":"003"},"attempt":17,"image":"exporter@sha256:f"}"#;
    let job: HomeSnapshotExportJobRequest<RecordedRequest> = serde_json::from_str(REQUEST).unwrap();
    assert_eq!(job.attempt, 17);
    assert_eq!(job.export.snapshot.home.receipt.storage_reference, "source");
    assert_eq!(job.view.volume_generation, "003");
    assert_eq!(serde_json::to_string(&job).unwrap(), REQUEST);
    let mut malformed = serde_json::to_value(&job).unwrap();
    malformed["view"]["foreign"] = true.into();
    assert!(serde_json::from_value::<HomeSnapshotExportJobRequest<RecordedRequest>>(malformed).is_err());
}

#[test]
fn job_observation_preserves_the_pending_view_and_phase() {
    const OBSERVATION: &str = r#"{"receipt":{"request_sha256":"sha","pod_reference":"export","pod_generation":"004"},"view":{"receipt":{"request_sha256":"sha","volume_reference":"view","volume_generation":"003"},"bound_volume":null},"phase":"pending"}"#;
    let observation: HomeSnapshotExportJobObservation = serde_json::from_str(OBSERVATION).unwrap();
    assert_eq!(observation.phase, HomeSnapshotExportJobPhase::Pending);
    assert_eq!(observation.receipt.pod_generation, "004");
    let HomeSnapshotViewObservation {bound_volume, ..} = &observation.view;
    assert!(bound_volume.is_none());
    assert_eq!(serde_json::to_string(&observation).unwrap(), OBSERVATION);
}
